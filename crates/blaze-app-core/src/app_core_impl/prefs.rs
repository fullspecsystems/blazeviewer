//! **Settings, keymap and theme** — the `AppCore` methods that apply user preferences
//! (task #125, the first concern split out of `app_core_impl.rs`).
//!
//! A separate `impl AppCore` block, not a separate type: Rust lets an inherent impl span
//! several modules in one crate, so every method here moved **byte-identically** from
//! `app_core_impl.rs` with no change to call sites, signatures or visibility. That is what
//! makes the split provable rather than merely tested — see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Apply the keymap edited in the Settings dialog: swap it in live (every keypress
    /// resolves through `self.keymap`, so future input uses it immediately) and persist
    /// `keymap.toml`. If the help overlay is open, rebuild it so its key labels — read
    /// from the live keymap — reflect the new bindings.
    pub fn apply_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
        if self.persist_prefs {
            self.keymap.save();
        }
        if self.overlay_shown && self.slot_content() == Some(SlotContent::Help) {
            self.show_overlay();
        }
        // The Help panel's shortcut labels just changed — nudge a native Help view to
        // re-pull (visibility didn't change, so the tick diff wouldn't catch it).
        if self.help_panel_visible() {
            self.emit_panels_changed();
        }
    }

    /// The shell says what the keys of the keyboard in use print (task #353), when it starts and whenever the
    /// keyboard layout changes: every letter and punctuation key, by its place. A press goes by that
    /// ([`shortcut_key`](crate::shortcut_key)), and a key that still goes by its place is called by what's on it
    /// there ([`names`](crate::shortcut_key::names)). Nothing said: the names of a US keyboard.
    ///
    /// Help is spelled anew here. Menus, their hints and the toolbar's tips are the shell's own, and it's the
    /// shell that knows the layout changed, so it spells those anew itself after this call.
    pub fn set_keyboard(&mut self, keys: &[crate::shortcut_key::Printed]) {
        crate::keymap::set_printed_keys(crate::shortcut_key::names(keys));
        if self.overlay_shown && self.slot_content() == Some(SlotContent::Help) {
            self.show_overlay();
        }
        if self.help_panel_visible() {
            self.emit_panels_changed();
        }
    }

    /// Re-apply the resolved appearance (task #46): retint the HUD's color scheme, set
    /// the effective letterbox fill, and — only when the resolved dark/light actually
    /// flipped — rebuild every visible overlay bitmap (they were composited with the
    /// old scheme) through the same invalidation a DPI change uses. Runs on
    /// `OsThemeChanged`, inside [`apply_settings`](Self::apply_settings), and from the
    /// shells right after the renderer stands up.
    pub fn refresh_theme(&mut self) {
        let dark = self.effective_dark();
        if let Some(r) = self.renderer.as_mut() {
            r.set_letterbox(self.settings.letterbox_for(dark));
        }
        if let Some(h) = self.hud.as_mut() {
            h.set_theme(hud::Theme::of(dark));
        }
        // The 3D model colour rides along (task #153): it is appearance too, and this runs when
        // the renderer stands up on both shells, before any model is decoded.
        blaze_decode::set_model_color(self.settings.model_color);
        blaze_decode::set_model_cut_color(self.settings.model_cut_color);
        // A text lies on the same colour (task #173).
        let (light, dark_one) = (self.settings.letterbox_light, self.settings.letterbox);
        if crate::text_file::theme::lies_on(light, dark_one) {
            self.text_changed();
        }
        // And how ANSI art is drawn (task #173), for the same reason.
        self.set_scene_look();
        self.tell_raw_look();
        if dark != self.hud_dark {
            self.hud_dark = dark;
            // Pie / scan card / info panel / tree / open hint all re-rasterize with the
            // new scheme. A plain transient toast keeps its old-scheme bitmap (it fades
            // out within ~1.3 s and its source content isn't retained).
            self.rescale_overlays();
        }
    }

    /// Apply the settings the user saved in the dialog: swap in the new model, apply
    /// the parts that aren't read live (hold delay, appearance + letterbox color,
    /// default scale mode), then persist to disk (an explicit user action — privacy
    /// #2). The nav-feel rates (start speed / ramp / max) and the info-panel opacity
    /// are read live, so swapping `self.settings` is enough for those.
    pub fn apply_settings(&mut self, mut new: settings::Settings) {
        // History belongs to explicit opens. A draft must never restore it on unpin.
        if new.picker_dir.is_some() || self.settings.picker_dir.is_some() {
            new.last_folder = None;
            if let Some(scan) = &mut self.dir_scan {
                scan.remember_folder = false;
            }
        }
        // The chosen speech model is the core's: a Settings window opened before it was chosen still has the old one.
        new.speech_model = self.settings.speech_model.clone();
        let old = std::mem::replace(&mut self.settings, new);
        self.apply_description_length(old.describe_max_tokens);
        self.apply_description_server(&old);

        // Held-key repeat delay is cached on the struct (the curve below reads the
        // rates live, but this one is a Duration captured at construction).
        self.initial_delay = Duration::from_millis(self.settings.hold_delay_ms as u64);

        self.set_library_downloads(self.settings.library_downloads);

        // Default slideshow interval → the live timer. A running slideshow's deadline is
        // `last_present + interval`, recomputed each tick, so this takes effect at once
        // (the `[`/`]` live override is just a different write to the same field).
        self.slideshow.interval = Duration::from_secs_f64(self.settings.slideshow_interval_secs);

        // Appearance + letterbox / background fill → HUD scheme + renderer (task #46);
        // rebuilds the overlay bitmaps when the resolved theme flipped.
        self.refresh_theme();

        // The 3D model look (task #153): spin speed and colour.
        self.apply_model_look(&old);
        self.apply_scene_look(&old);
        self.apply_raw_look(&old);

        // Default scale mode: apply live if it changed (re-frames + reloads at the new
        // fit). `set_scale_mode` redraws for us.
        let scale_changed = old.scale_mode != self.settings.scale_mode;
        if scale_changed {
            self.set_scale_mode(scale_mode_of(self.settings.scale_mode));
        }

        if old.sound_picture != self.settings.sound_picture {
            self.sound_picture_changed();
        }

        // An explicit Settings change to theme / mute supersedes a CLI session override
        // (--theme / --mute) for the rest of this launch, so the dialog choice takes effect and
        // the override no longer masks it (and the saved value below is the user's real choice).
        if old.appearance_mode != self.settings.appearance_mode {
            self.launch.theme = None;
        }
        if old.mute_live_audio != self.settings.mute_live_audio {
            self.launch.mute = None;
            self.apply_audio_mute();
        }

        // Subtitle appearance → the live engine (task #90.4). The rasterizer caches on
        // (text, params), so a changed style rebuilds the bitmap on the very next tick —
        // which is what makes the Settings preview and a playing film agree.
        self.subtitles.style = self.settings.subtitle_style.clone();
        // …and the forced-subtitles preference (task #99). Same lesson as post-mortem bug
        // #2: a preference that only reaches the engine at construction saves to disk and
        // does nothing until relaunch, which reads as the setting being broken. The next
        // tick re-resolves through `resolve_display`, so turning it off drops the signs
        // immediately (`tick_subtitles`'s single clearing exit) rather than at next launch.
        self.subtitles.selection.always_forced = self.settings.forced_subtitles;
        // Whoever turns it on wants to see it (task #305), and subtitles are off at first. C still hides them.
        if self.settings.automatic_transcription && !old.automatic_transcription {
            self.settings.subtitles = true;
            self.subtitles.selection.enabled = true;
            (self.transcription.recordings, self.transcription.films) = (None, false);
        }

        // Persist the whole model (atomic write; best-effort). Not from a test: one of those once left
        // its own album in the settings of whoever ran it.
        if self.persist_prefs {
            self.settings.save();
        }

        // A new info-line alignment (or opacity/theme) re-places the line at once, which
        // re-lifts/re-caps its colliders (panel + tree) for the new span.
        if old.info_line_align != self.settings.info_line_align && self.info_line_shown {
            self.show_info_line();
        }

        // The "show image info" default also applies live — flipping it in Settings shows or
        // hides the current line, not just the next launch.
        if old.show_image_info != self.settings.show_image_info {
            self.info_line = self.settings.show_image_info;
        }
        // The field toggles (filename / resolution / codec) are read live by info_line_*(), so
        // if the line is up, re-place it to reflect the new content — or hide it if the change
        // left no fields on (info_line_visible now returns false).
        let fields_changed = old.info_show_folder != self.settings.info_show_folder
            || old.info_show_filename != self.settings.info_show_filename
            || old.info_show_resolution != self.settings.info_show_resolution
            || old.info_show_codec != self.settings.info_show_codec;
        if self.info_line
            && (fields_changed || old.show_image_info != self.settings.show_image_info)
        {
            if self.info_line_visible() {
                self.show_info_line();
            } else {
                self.hide_info_line();
            }
        } else if !self.info_line && old.show_image_info != self.settings.show_image_info {
            self.hide_info_line();
        }

        // Redraw so the new letterbox shows even when the scale mode didn't change,
        // and rebuild the info panel so a new opacity takes effect immediately.
        if self.overlay_shown {
            self.show_overlay();
        } else if !scale_changed {
            self.draw();
        }

        // Re-pull the native panels: their opacity (and theme) come from settings but aren't
        // in the panel snapshot, so without this a *natively* presented tree/inspector (the
        // egui overlay on winit; the SwiftUI panels on mac) wouldn't pick up a Panel-opacity
        // change until the next unrelated repaint.
        self.emit_panels_changed();
    }

    /// The primary *keymap* binding for an action (numpad alternates skipped), bypassing
    /// [`help_shortcut`](Self::help_shortcut)'s menu-accelerator preference. For the help
    /// rows that teach the viewer's bare-key habits — Open O / ⇧O, Quit Esc — where the
    /// ⌘-chord is the one every Mac user already knows (owner call, 2026-07-03).
    pub fn keymap_shortcut(&self, action: Action) -> String {
        self.keymap
            .bindings_for(action)
            .iter()
            .find(|c| !c.code.is_numpad())
            .map(|c| c.shortcut_label())
            .unwrap_or_default()
    }

    /// The light/dark preference in effect: a `--theme` launch override wins for this session,
    /// else the saved [`settings::AppearanceMode`]. Read at every place the theme is applied so a
    /// scripted `--theme dark` holds without ever touching (or persisting) the saved value.
    pub fn effective_appearance(&self) -> settings::AppearanceMode {
        self.launch.theme.unwrap_or(self.settings.appearance_mode)
    }

    /// Both the keyboard shortcut and Settings must affect the current player.
    pub(super) fn apply_audio_mute(&mut self) {
        self.apply_video_mute();
        let muted = self.effective_mute();
        let Some(pb) = self.playback.as_mut() else {
            return;
        };
        if pb.kind() != blaze_decode::AnimationKind::LivePhoto {
            return;
        }
        if muted {
            pb.live_audio_paused = false;
            self.effects.push(contract::CoreEffect::StopLiveAudio);
        } else if pb.is_playing() {
            if let Some(item) = self.displayed_item {
                self.start_live_audio(item);
            }
        }
    }

    /// Whether Live Photo audio is muted right now: a `--mute` launch override wins for this
    /// session, else the saved `mute_live_audio`. Cleared by an explicit user mute toggle.
    pub fn effective_mute(&self) -> bool {
        self.launch.mute.unwrap_or(self.settings.mute_live_audio)
    }

    /// The **resolved** dark/light flag (task #46): the `Appearance` preference against
    /// the live OS theme — `System` follows [`os_dark`](AppCore::os_dark) (kept current
    /// by the shell's `OsThemeChanged` reports); `Light`/`Dark` pin it.
    pub fn effective_dark(&self) -> bool {
        match self.effective_appearance() {
            settings::AppearanceMode::System => self.os_dark,
            settings::AppearanceMode::Light => false,
            settings::AppearanceMode::Dark => true,
        }
    }

    /// The letterbox / background fill for the resolved theme (task #46) — what the
    /// shells hand `Renderer::set_letterbox` when the renderer first stands up.
    pub fn effective_letterbox(&self) -> [u8; 3] {
        self.settings.letterbox_for(self.effective_dark())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::contract::CoreEvent;

    /// A French keyboard has no key that prints "[". Slideshow Faster is on the key where a US keyboard has it,
    /// which prints "^" there, and Help said "[".
    #[test]
    fn help_names_a_key_that_goes_by_its_place_by_what_it_prints() {
        use crate::blaze_key::BlazeKey;
        use crate::shortcut_key::Printed;
        let key = |place, prints: Option<char>, shown: &str| Printed {
            place,
            prints,
            shown: shown.into(),
        };
        let french = [
            key(BlazeKey::BracketLeft, None, "^"),
            key(BlazeKey::KeyZ, Some('w'), "W"),
            key(BlazeKey::KeyW, Some('z'), "Z"),
        ];
        let mut core = test_core();
        assert_eq!(core.keymap_shortcut(Action::SlideshowFaster), "[");
        assert_eq!(core.keymap_shortcut(Action::RandomPrev), "Z");
        // The Mac's own Help panel is on screen.
        core.native_help = true;
        core.toggle_help();
        core.effects.clear();
        core.set_keyboard(&french);
        assert_eq!(core.keymap_shortcut(Action::SlideshowFaster), "^");
        // Previous Random is on the key that prints Z, wherever that is, and is called Z.
        assert_eq!(core.keymap_shortcut(Action::RandomPrev), "Z");
        let panels = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(core.effects.iter().any(panels), "Help is spelled anew");
        // Back on a US keyboard.
        core.set_keyboard(&[]);
        assert_eq!(core.keymap_shortcut(Action::SlideshowFaster), "[");
    }

    #[test]
    fn os_theme_resolves_through_the_appearance_preference() {
        let mut core = test_core();
        // Default: System, dark until the shell reports (the pre-#46 look).
        assert!(core.effective_dark());
        assert_eq!(core.effective_letterbox(), core.settings.letterbox);

        // The OS flips to light → System follows, and refresh_theme tracks the flip.
        core.handle(CoreEvent::OsThemeChanged { dark: false });
        assert!(!core.effective_dark());
        assert!(!core.hud_dark, "refresh_theme applied the resolved theme");
        assert_eq!(core.effective_letterbox(), core.settings.letterbox_light);

        // Forced Light / Dark ignore the OS theme entirely.
        core.settings.appearance_mode = settings::AppearanceMode::Dark;
        assert!(core.effective_dark());
        assert_eq!(core.effective_letterbox(), core.settings.letterbox);
        core.settings.appearance_mode = settings::AppearanceMode::Light;
        core.os_dark = true;
        assert!(!core.effective_dark());

        // A redundant report is change-free (hud_dark only moves on a real flip).
        core.settings.appearance_mode = settings::AppearanceMode::System;
        core.refresh_theme();
        assert!(core.hud_dark);
        core.handle(CoreEvent::OsThemeChanged { dark: true });
        assert!(core.hud_dark);
    }
}
