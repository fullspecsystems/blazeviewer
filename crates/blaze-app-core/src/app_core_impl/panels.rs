//! **Panels, overlay and the info line** — the `AppCore` half of [`crate::panels`] and
//! [`crate::overlay`] (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! Everything the viewer shows *about* the current item rather than the item itself: the
//! help overlay, the inspector tabs (info / EXIF / details / text / describe), and the info
//! line along the bottom edge.
//!
//! The UI philosophy these implement is in the root `CLAUDE.md`: every one of these is a
//! keypress away and every one is dismissible. Nothing here may put itself back on screen.
//!
//! ⚠ `emit_panels_changed` is `pub(super)` and has ~23 callers across the whole crate — it
//! is the "something a panel displays just changed" notifier, not a panels-local helper.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

/// In Text and Describe, which work on a song's cover.
pub(super) const NO_COVER: &str = "This track doesn't have a cover.";

/// A menu's title for a list of keys: "Delete from Library…" is "Delete from library" there.
fn sentence_case(title: &str) -> String {
    let title = title.trim_end_matches('…');
    match title.split_once(' ') {
        Some((first, rest)) => format!("{first} {}", rest.to_lowercase()),
        None => title.to_string(),
    }
}

impl AppCore {
    pub fn context_guide(&self) -> Option<crate::documentation::Guide> {
        use crate::documentation::Guide;
        if self.disc_notice().is_some()
            || self
                .displayed_item
                .is_some_and(|i| self.source.feature(i).is_some_and(|t| t.dvd.is_none()))
        {
            Some(Guide::BluRay)
        } else if self.pdf_presented() {
            Some(Guide::Pdf)
        } else if self.displayed_is_video() {
            Some(Guide::Video)
        } else {
            None
        }
    }

    /// Toggle the keybindings help panel (`/` or `?`). Shares the single HUD overlay
    /// slot with the Inspector (interim), so opening it replaces whichever tab was
    /// showing; while `Tab`-hidden it reveals instead of closing (the reveal rule).
    pub fn toggle_help(&mut self) {
        self.panels.toggle_help();
        self.refresh_slot();
    }

    /// Toggle rich-panel visibility (`Tab`, task #54): hide the Inspector/Help/tree
    /// **and** the basic `i` info line without closing/un-toggling any of them, or
    /// reveal them all. No-op when nothing is open (including the line). Toasts and
    /// hints stay their own ephemeral layer, untouched by `Tab`.
    pub fn toggle_panels(&mut self) {
        self.pdf_pane_restore = None; // An explicit choice inside a PDF wins on exit.
        if !self.panels.toggle_hidden(
            self.folder_tree_open || self.browse.visible,
            self.info_line || self.bar_stays(),
        ) {
            return;
        }
        if self.panels.hidden {
            self.browse_take_keys(false); // Browse goes with the others, and the arrows are the photo's
        }
        if self.browse.visible {
            self.emit_panels_changed();
        }
        self.refresh_tree_visibility();
        self.refresh_slot();
    }

    /// Re-render or clear the shared overlay slot after panel state changed, and sync
    /// the info line's drawn state alongside it — both can flip on any action that
    /// touches `panels.hidden`, and this is the one choke point nearly all of them
    /// already call.
    pub(super) fn refresh_slot(&mut self) {
        if self.slot_content().is_some() {
            self.show_overlay();
        } else {
            self.hide_overlay();
        }
        self.refresh_info_line_visibility();
    }

    /// Apply the info line's visibility after a hide/reveal: hide it while
    /// `Tab`-hidden (state stays "on" for when panels reveal), draw it when revealed
    /// — mirrors `refresh_tree_visibility`. Applied eagerly rather than left to the
    /// next tick, since the app sleeps when idle and a tick may not run again soon.
    pub(super) fn refresh_info_line_visibility(&mut self) {
        if self.info_line && !self.panels.hidden {
            if !self.info_line_shown || self.info_line_item != self.displayed_item {
                self.show_info_line();
            }
        } else if self.info_line_shown {
            self.hide_info_line();
        }
    }

    /// `i` (the basic one-line info readout) or `Shift+I` (the Inspector's Details
    /// tab). Independent (task #54): opening/closing one never touches the other —
    /// the two can be on at once, the line sitting below the panel. When shown the
    /// line appears immediately (idle); after navigation it reappears once you stop
    /// (see the tick). `Tab`-hidden is the one thing they share (it's a single master
    /// switch): `i` while hidden follows the same reveal rule as `Shift+I`/Help/tree —
    /// reveal everything first, and only ever end up *shown*, never toggled off with
    /// nothing visibly changing.
    pub fn toggle_info(&mut self, full: bool) {
        if full {
            self.panels.toggle_inspector(InspectorTab::Details);
            self.refresh_slot();
        } else if self.panels.reveal() {
            self.info_line = true;
            self.refresh_tree_visibility();
            self.refresh_slot();
        } else {
            // Explicit visibility supersedes a transient playback reveal. A
            // later hover exit must never resurrect a line the user just hid.
            self.video_osd = None;
            self.info_line = !self.info_line;
            if self.info_line {
                self.show_info_line();
            } else {
                self.hide_info_line();
            }
        }
    }

    /// The keybindings help table: a title row, then every hotkey → action as a
    /// shaded-key / description pair. The key labels are read from the live keymap
    /// (task #8 — single source of truth), so rebinding a key updates the help. A
    /// few rows stay curated: pan (shown as arrow glyphs) and help (`/ or ?`).
    /// The user-facing shortcut hint for an action, formatted for this platform: on macOS the
    /// menu's ⌘-accelerator ([`menu::macos_menu_chord`]) where one exists — so Copy shows ⌘C and
    /// Move to Trash shows ⌘⌫, matching the menu bar rather than the keymap's legacy binding —
    /// else the primary keymap binding as Mac symbols; on Windows/Linux the spelled-out primary
    /// binding. Empty when unbound.
    pub fn help_shortcut(&self, action: Action) -> String {
        #[cfg(target_os = "macos")]
        if let Some(chord) = crate::keymap::macos_menu_chord(action) {
            return chord.mac_symbol();
        }
        self.keymap_shortcut(action)
    }

    /// The Help panel model (task #54): grouped sections (description + shortcut),
    /// sourced from the live keymap / menu so customized bindings and platform
    /// symbols stay correct. The HUD projects it via `render_shortcuts`; presenters
    /// consume it directly.
    pub fn help_panel(&self) -> HelpPanel {
        let sc = |a: Action| self.help_shortcut(a);
        let two =
            |a: Action, b: Action| format!("{} / {}", self.help_shortcut(a), self.help_shortcut(b));
        let row = |desc: &str, shortcut: String| (desc.to_string(), shortcut);
        // Platform wording for the trash action (the shortcut itself comes from `help_shortcut`).
        let trash = match cfg!(windows) {
            true => "Delete to Recycle Bin",
            false => "Move to Trash",
        };
        // In a photo library they're about that, and there may be only one.
        let deletes = self.delete_titles().map(|t| t.map(sentence_case));
        let (trash, for_good) = match deletes {
            Some([first, all, _]) => (first, all),
            None => (trash.to_string(), "Delete permanently".to_string()),
        };

        let section = |title: &str, rows: Vec<(String, String)>| HelpSection {
            title: title.to_string(),
            rows,
        };
        let sections = vec![
            section(
                "Navigation",
                vec![
                    row("Next image", sc(Action::Next)),
                    row(
                        if self.next_at_end().is_some() {
                            "Play next title"
                        } else {
                            "Next even while playing"
                        },
                        sc(Action::SkipNext),
                    ),
                    row("Previous image", sc(Action::Prev)),
                    row("Blaze ahead (hold)", sc(Action::Next)),
                    // When it fits the window; Pan is under View & Zoom.
                    row("Change photo", two(Action::PanLeft, Action::PanRight)),
                    row("Random image", sc(Action::Random)),
                    row("Previous random", sc(Action::RandomPrev)),
                    row("Slideshow", sc(Action::SlideshowToggle)),
                    row(
                        "Slideshow faster / slower (hold)",
                        two(Action::SlideshowFaster, Action::SlideshowSlower),
                    ),
                ],
            ),
            section(
                "View & Zoom",
                vec![
                    row("Fit to screen", sc(Action::ScaleFit)),
                    row("Crop to fill", sc(Action::ScaleFill)),
                    row("Toggle 1:1 and fit", sc(Action::ToggleOriginal)),
                    row("Zoom out / in", two(Action::ZoomOut, Action::ZoomIn)),
                    row("Pan", "\u{2190} \u{2191} \u{2193} \u{2192}".to_string()),
                    #[cfg(target_os = "macos")]
                    row("Select PDF text", "Drag".to_owned()),
                    #[cfg(target_os = "macos")]
                    row("Pan over PDF text", "⌥ Drag".to_owned()),
                    #[cfg(target_os = "macos")]
                    row("Copy selected PDF text", sc(Action::Copy)),
                    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
                    row("Select PDF text", "Drag".to_owned()),
                    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
                    row("Pan over PDF text", "Alt+Drag".to_owned()),
                    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
                    row("Copy selected PDF text", sc(Action::Copy)),
                    row(
                        "Rotate right / left",
                        two(Action::RotateCw, Action::RotateCcw),
                    ),
                    row(
                        "Flip / pin compare",
                        two(Action::CompareToggle, Action::ComparePin),
                    ),
                    row("Quick Full Screen", sc(Action::Fullscreen)),
                ],
            ),
            section(
                "Playback",
                vec![
                    row(
                        match self.displayed_item.and_then(|i| self.source.feature(i)) {
                            Some(f) if f.is_main() => "Play / pause main feature",
                            Some(_) => "Play / pause title",
                            None => "Play / pause",
                        },
                        sc(Action::PlayPause),
                    ),
                    row(
                        "Previous / next frame",
                        two(Action::FramePrev, Action::FrameNext),
                    ),
                    row("Previous chapter", sc(Action::ChapterPrev)),
                    row("Next chapter", sc(Action::ChapterNext)),
                    row(
                        "Play slower / faster",
                        two(Action::SpeedSlower, Action::SpeedFaster),
                    ),
                    row("Mute", sc(Action::MuteLiveAudio)),
                    row("Subtitles on/off", sc(Action::ToggleSubtitles)),
                    row("Next subtitle track", sc(Action::SubtitleCycle)),
                ],
            ),
            section(
                "Files & App",
                vec![
                    // Open and Quit show the *keymap* keys (O / ⇧O / Esc), not the menu's
                    // ⌘-chords `sc` would prefer — the bare keys are the ones this help
                    // exists to teach; every Mac user already knows ⌘O and ⌘Q.
                    row("Open file", self.keymap_shortcut(Action::OpenFile)),
                    row("Open folder", self.keymap_shortcut(Action::OpenFolder)),
                    #[cfg(target_os = "macos")]
                    row("Open Photos library", sc(Action::OpenLibrary)),
                    row("Copy image", sc(Action::Copy)),
                    row("Copy file path", sc(Action::CopyPath)),
                    row("Save rotation", sc(Action::SaveRotation)),
                    row("Export mode", sc(Action::ExportMode)),
                    row(
                        // The Mac's is the menu's, which opens the panel as well. Elsewhere the key only works in it.
                        match cfg!(target_os = "macos") {
                            true => "Export…",
                            false => "Export: export with these settings",
                        },
                        sc(Action::Export),
                    ),
                    // In Export mode `Y` flicks between the export and the original (rung 3).
                    row("Export: show the original", sc(Action::CompareToggle)),
                    row("Check or uncheck", sc(Action::ToggleSelected)),
                    row("Show checked", sc(Action::ShowSelected)),
                    row("Check all", sc(Action::SelectAll)),
                    row("Uncheck all", sc(Action::DeselectAll)),
                    row("Undo", sc(Action::Undo)),
                    row("Rename", sc(Action::Rename)),
                    row(&trash, sc(Action::Delete)),
                    row(&for_good, sc(Action::DeletePermanent)),
                    row("Recursive (this folder)", sc(Action::Recursive)),
                    row("Refresh", sc(Action::Refresh)),
                    row("Info panel", sc(Action::Info)),
                    row("Detailed info panel", sc(Action::FullExif)),
                    row("Text in image", sc(Action::ShowImageText)),
                    row("Browse", sc(Action::Browse)),
                    row("Folder tree", sc(Action::FolderTree)),
                    row("Thumbnails", sc(Action::Thumbnails)),
                    row("Hide/show panels", sc(Action::TogglePanels)),
                    row("Parent folder", sc(Action::OpenParent)),
                    row(
                        match cfg!(target_os = "macos") {
                            true => "Go to page or date",
                            false => "Go to page in PDF",
                        },
                        sc(Action::GoToPage),
                    ),
                    row(
                        match self.source.remote() {
                            true => "Newest photo",
                            false => "First photo",
                        },
                        sc(Action::GoToFirst),
                    ),
                    row(
                        match self.source.remote() {
                            true => "Oldest photo",
                            false => "Last photo",
                        },
                        sc(Action::GoToLast),
                    ),
                    row(
                        "Previous / next folder",
                        two(Action::PrevFolder, Action::NextFolder),
                    ),
                    row("Settings", sc(Action::Settings)),
                    row("Quit", self.keymap_shortcut(Action::Quit)),
                    // Curated: the two real keys are "/" and "?" — `two()` would render
                    // the ⇧/ chord, and the keymap's names can't say "?" (the renderer
                    // dims only the spaced " / " separator, so the "/" key stays bright).
                    row("Help", "/ / ?".to_string()),
                ],
            ),
        ];
        let mut sections = sections;
        for section in &mut sections {
            section.rows.retain(|(what, _)| !what.is_empty());
        }
        HelpPanel {
            guide: self.context_guide(),
            sections,
        }
    }

    /// What the single **rich-panel** overlay slot shows right now, priority-resolved:
    /// Help > the Inspector's active tab. `None` = no rich panel (everything closed or
    /// `Tab`-hidden). The basic `i` line is a separate layer — see `info_line`.
    pub fn slot_content(&self) -> Option<SlotContent> {
        use crate::overlay::PanelContent;
        match self.panels.content() {
            Some(PanelContent::Help) => Some(SlotContent::Help),
            Some(PanelContent::Export) => Some(SlotContent::Export),
            // Both shells draw the transcript themselves, so the HUD has nothing of its own for it.
            Some(PanelContent::Tab(InspectorTab::Details | InspectorTab::Transcript)) => {
                Some(SlotContent::Details)
            }
            Some(PanelContent::Tab(InspectorTab::Text)) => Some(SlotContent::Text),
            Some(PanelContent::Tab(InspectorTab::Describe)) => Some(SlotContent::Describe),
            None => None,
        }
    }

    /// Whether the current overlay-slot content is presented **natively** by the host
    /// (so the core suppresses its HUD rasterization): Help when `native_help`, and any
    /// Inspector tab when `native_inspector`. The tree joins as it goes native.
    fn slot_is_native(&self) -> bool {
        match self.slot_content() {
            Some(SlotContent::Help) => self.native_help,
            Some(SlotContent::Details | SlotContent::Text | SlotContent::Describe) => {
                self.native_inspector
            }
            // Export mode has no HUD rendition: both shells draw it (SwiftUI / egui).
            Some(SlotContent::Export) => true,
            None => false,
        }
    }

    /// Whether the **native** Inspector panel should be visible right now — the signal the
    /// mac host reads (via FFI) to show/hide its SwiftUI Inspector: the Inspector is open
    /// on some tab, not `Tab`-hidden, and the host presents it natively.
    pub fn inspector_panel_visible(&self) -> bool {
        // `content()` rather than `inspector.is_some()`: Export mode (task #89) covers an
        // open Inspector without closing it.
        self.native_inspector
            && matches!(
                self.panels.content(),
                Some(crate::overlay::PanelContent::Tab(_))
            )
    }

    /// A content snapshot of the Inspector's active tab (task #54) — for the tick's
    /// change diff and (indirectly) the host's re-pull. Details when the Inspector is
    /// closed (only read while visible, i.e. on some tab).
    pub fn inspector_snapshot(&self) -> crate::panels::InspectorSnapshot {
        self.tool_snapshot(self.inspector_tab().into())
    }

    /// Whether the **native** Help panel should be visible right now — the signal the
    /// mac host reads (via FFI) to show/hide its SwiftUI Help view. Help open, not
    /// `Tab`-hidden, and the host presents it natively.
    pub fn help_panel_visible(&self) -> bool {
        self.native_help && self.panels.help && !self.panels.hidden
    }

    /// Whether the **native** empty-state Open panel should be visible — the welcome
    /// surface shown when no photos are loaded (and no scan is bootstrapping). The host
    /// reads this to show/hide its native view, gated on the native flag.
    pub fn open_panel_visible(&self) -> bool {
        self.native_open
            && self.source.is_empty()
            && !self.scanning
            && !self.launching
            && self.opening.is_none()
            && self.archive_load.is_none()
            && !self.library_open()
    }

    /// Push the [`CoreEffect::PanelsChanged`] marker so the host re-pulls the native
    /// panel model — deduped (the drain can pull once for several mutations in a tick).
    pub(super) fn emit_panels_changed(&mut self) {
        if !self
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::PanelsChanged))
        {
            self.effects.push(contract::CoreEffect::PanelsChanged);
        }
    }

    /// The Inspector ▸ Text tab model (task #54): the semantic scan state for the
    /// displayed photo, read from the RAM-only caches. Pure projection — building
    /// it kicks nothing off (the show path calls `ensure_text_scan` separately).
    pub fn text_panel(&self) -> TextPanel {
        self.tools.built(crate::tools::Tool::Text);
        let body = match self.displayed_item {
            None => TextBody::NoPhoto,
            Some(_) if self.no_picture().is_some() => TextBody::Ready {
                qr: Vec::new(),
                paragraphs: Vec::new(),
                ocr_error: self.no_picture(),
            },
            Some(item) => match self.recognized_text.get(&item) {
                Some(r) => TextBody::Ready {
                    qr: r.qr.clone(),
                    paragraphs: r.lines.clone(),
                    ocr_error: r.ocr_error.clone(),
                },
                // Nothing is read until there's a picture, so don't wait for it.
                None if self.failure_presented() => TextBody::Ready {
                    qr: Vec::new(),
                    paragraphs: Vec::new(),
                    ocr_error: Some(self.current_decode_error()),
                },
                None if self.file_not_here(item) => TextBody::Ready {
                    qr: Vec::new(),
                    paragraphs: Vec::new(),
                    ocr_error: Some(self.no_text_yet().into()),
                },
                // A tool that a layout brought reads nothing, so it doesn't say that it does (#351).
                None if self.text_waits_to_be_asked(item) => {
                    TextBody::Idle(self.offers("Read Text", Action::ShowImageText))
                }
                None => TextBody::Scanning,
            },
        };
        let (page_text, page_text_note) = self.pdf_page_text();
        TextPanel {
            caption: self.caption().cloned(),
            body,
            page_text,
            page_text_note,
        }
    }

    /// The Inspector ▸ Describe tab model (task #54): the semantic describe state
    /// for the displayed photo. Pure projection of the RAM-only caches.
    pub fn describe_panel(&self) -> DescribePanel {
        self.tools.built(crate::tools::Tool::Describe);
        let text = self.displayed_item.is_some_and(|i| self.item_is_text(i));
        let body = match self.displayed_item {
            None => DescribeBody::NoPhoto,
            Some(_) if self.nothing_to_describe().is_some() => {
                DescribeBody::Error(self.nothing_to_describe().unwrap_or_default())
            }
            Some(item) => match self.descriptions.get(&item) {
                Some(Ok(text)) => DescribeBody::Ready(text.clone()),
                Some(Err(msg)) => DescribeBody::Error(msg.clone()),
                None if self.describe_scan.as_ref().is_some_and(|s| s.item == item) => {
                    DescribeBody::Busy(if text {
                        "Summarizing…"
                    } else {
                        "Describing…"
                    })
                }
                None => match self.waits_for_model(item) {
                    Some(w) => DescribeBody::Waiting(w.text.clone(), w.by_itself),
                    None if text => {
                        DescribeBody::Idle(self.offers("Summarize", Action::DescribeImage))
                    }
                    None => DescribeBody::Idle(self.offers("Describe", Action::DescribeImage)),
                },
            },
        };
        let partly = |i: usize| self.text_view.partly.contains(&i);
        let title = match (&body, self.displayed_item) {
            _ if !text => DescribePanel::TITLE,
            (DescribeBody::Ready(_), Some(item)) if partly(item) => DescribePanel::OF_THE_BEGINNING,
            _ => DescribePanel::SUMMARY,
        };
        DescribePanel {
            title,
            asks: !text,
            body,
        }
    }

    /// The Inspector ▸ Details tab model (task #54): the full metadata table.
    pub fn details_panel(&self) -> DetailsPanel {
        self.tools.built(crate::tools::Tool::Details);
        DetailsPanel {
            rows: self.exif_rows(),
        }
    }

    /// Rasterize the active **rich panel** (Inspector tab or Help) and draw it,
    /// lifted above the info-line strip if that line shares the corner. The help
    /// overlay uses a larger font than the info panels. The basic `i` line is drawn
    /// separately by [`show_info_line`](Self::show_info_line).
    pub fn show_overlay(&mut self) {
        // A natively-presented panel (Help on the mac host) is drawn by the shell, not
        // the HUD — suppress the CPU rasterization entirely. Clear any HUD panel left
        // from a previous slot (e.g. switching Details → Help) so it doesn't linger
        // under the native view; the tick's visibility diff emits the marker.
        if self.slot_is_native() {
            if self.overlay_shown {
                self.hide_overlay();
            }
            return;
        }
        let px = (15.0 * self.viewport.scale_factor).max(8.0);
        let pad = (7.0 * self.viewport.scale_factor).round().max(2.0) as u32;
        // The info / EXIF panels honor the user's opacity setting; the help overlay
        // keeps the standard translucency. Both take the active theme's panel color.
        let theme = self.hud.as_ref().map_or(hud::Theme::DARK, |h| h.theme());
        let info_bg = theme.bg_for_opacity(self.settings.panel_opacity);
        // Resolve the Live Photo pairing (cached; one stat) so the detailed table can
        // label it.
        if let Some(item) = self.displayed_item {
            self.live_motion_path(item);
        }
        // Cap the paragraph panels to a readable column, never wider than the window
        // allows at this margin.
        let margin = self.overlay_margin();
        let para_max_w = ((self.viewport.width as i32 - 2 * margin as i32).max(1) as u32)
            .min((440.0 * self.viewport.scale_factor) as u32);
        let max_h = (self.viewport.height as i32 - 2 * margin as i32).max(1);
        let panel = match self.slot_content() {
            None => return,
            Some(SlotContent::Details) => {
                // Warm the EXIF read once so the table build (and its per-frame rebuilds
                // during playback) never re-read the file.
                if let Some(item) = self.displayed_item {
                    self.ensure_exif_cached(item);
                }
                let model = self.details_panel();
                let Some(hud) = self.hud.as_ref() else {
                    return;
                };
                if model.rows.is_empty() {
                    return;
                }
                // Interim HUD projection: core rows → the rasterizer's table rows.
                let rows: Vec<Row> = model.rows.into_iter().map(hud_row).collect();
                hud.render_table(&rows, px, pad, info_bg)
            }
            Some(SlotContent::Help) => {
                let help_px = (15.0 * self.viewport.scale_factor).max(10.0);
                let model = self.help_panel();
                let Some(hud) = self.hud.as_ref() else {
                    return;
                };
                let sections: Vec<hud::ShortcutSection> = model
                    .sections
                    .into_iter()
                    .map(|s| hud::ShortcutSection {
                        title: s.title,
                        rows: s.rows,
                    })
                    .collect();
                hud.render_shortcuts(&sections, help_px, theme.bg, max_h)
            }
            Some(SlotContent::Text) => {
                if self.current.is_none() {
                    return;
                }
                // The panel tracks the displayed photo while open, so settling on a
                // new item kicks its scan here (no-op when cached / already running).
                self.ensure_text_scan();
                let lines = self.text_panel().lines();
                let Some(hud) = self.hud.as_ref() else {
                    return;
                };
                hud.render_paragraph(&lines, px, pad, info_bg, para_max_w, max_h)
            }
            // Never reached (the slot is always native), but a HUD has nothing to draw here.
            Some(SlotContent::Export) => return,
            Some(SlotContent::Describe) => {
                if self.current.is_none() {
                    return;
                }
                // Auto-describe (opt-in, `describe_auto`): only while the panel is already
                // open (this arm), so it's never a passive background send — the user chose
                // to be looking at descriptions. Off by default for privacy + token cost; on,
                // settling on a new photo describes it without another `D`. (This is a settle
                // path, not a per-frame one, so hold-to-blaze doesn't machine-gun the backend.)
                if self.describes_by_itself() {
                    self.ensure_describe_scan(None);
                }
                let lines = self.describe_panel().lines();
                let Some(hud) = self.hud.as_ref() else {
                    return;
                };
                hud.render_paragraph(&lines, px, pad, info_bg, para_max_w, max_h)
            }
        };
        let Some((bitmap, w, h)) = panel else {
            return;
        };
        // Lift the panel above the info line only when the line actually overlaps this
        // panel's horizontal span (task #54). The rich panel is bottom-right-anchored:
        // its span is `[sw - margin - w, sw - margin]`. Right inset stays `margin`.
        let sw = self.viewport.width as f32;
        let px1 = sw - margin as f32;
        let bottom = margin + self.info_line_reserve_for(px1 - w as f32, px1);
        if let Some(a) = self.renderer.as_mut() {
            a.set_overlay(Some((&bitmap, w, h)), margin, bottom);
        }
        self.overlay_shown = true;
        self.overlay_item = self.displayed_item;
        self.draw();
    }

    /// The info line's horizontal span `[x0, x1]` in physical px when it's drawn,
    /// from its alignment + rasterized width + the corner margin. `None` when the
    /// line isn't shown. The core-owned footprint every colliding layer reserves
    /// against (and, later, what the native presenters inset their layout by).
    fn info_line_span(&self) -> Option<(f32, f32)> {
        if !self.info_line_shown || self.info_line_w == 0 {
            return None;
        }
        let sw = self.viewport.width as f32;
        let w = self.info_line_w as f32;
        let m = self.overlay_margin() as f32;
        let x0 = match self.settings.info_line_align {
            settings::InfoLineAlign::Left => m,
            settings::InfoLineAlign::Center => ((sw - w) * 0.5).max(0.0),
            settings::InfoLineAlign::Right => (sw - m - w).max(0.0),
        };
        Some((x0, x0 + w))
    }

    /// The vertical strip (line height + gap) a layer must yield to clear the info
    /// line **iff** its horizontal `[px0, px1]` span overlaps the line's — so a panel
    /// on the opposite side reserves nothing, but a wide centered line that spans the
    /// whole width pushes both corner panels *and* the toast. `0` when there's no
    /// overlap or the line is hidden.
    pub(super) fn info_line_reserve_for(&self, px0: f32, px1: f32) -> u32 {
        let Some((lx0, lx1)) = self.info_line_span() else {
            return 0;
        };
        // A small gap so touching (not overlapping) edges don't trigger a reserve.
        let gap = 6.0 * self.viewport.scale_factor;
        if px0 < lx1 + gap && lx0 < px1 + gap {
            self.info_line_h + gap.round() as u32
        } else {
            0
        }
    }

    /// The info line's alignment as the renderer's [`blaze_render::HAlign`].
    fn info_line_halign(&self) -> blaze_render::HAlign {
        match self.settings.info_line_align {
            settings::InfoLineAlign::Left => blaze_render::HAlign::Left,
            settings::InfoLineAlign::Center => blaze_render::HAlign::Center,
            settings::InfoLineAlign::Right => blaze_render::HAlign::Right,
        }
    }

    /// Rasterize + upload the basic info line (`i`) into its own bottom-anchored layer
    /// at the configured alignment, then re-place any colliding panel/tree/toast above
    /// it. A no-op without a font/photo (the tick retries on settle). Mirrors
    /// [`show_overlay`](Self::show_overlay) but for the ephemeral line.
    /// The full one-line readout — `rel · W×H · CODEC[· Live]`, each field gated by its
    /// Settings toggle — or `None` with no photo. The HUD (winit) rasterizes this whole string;
    /// the native shell instead reads `info_line_main` + `info_line_codec` (codec as a pill).
    pub fn info_line_content(&self) -> Option<String> {
        let meta = self.info_meta()?;
        let mut parts = self.info_line_parts(&meta);
        let codec = self.info_line_codec();
        if !codec.is_empty() {
            parts.push(codec);
        }
        if self.info_line_is_live() {
            parts.push("Live".to_string()); // a Live Photo's motion is playable (P)
        }
        Some(parts.join(" · "))
    }

    /// The name (folder / filename) and resolution fields, each gated by its Settings toggle
    /// (shared by the full HUD string and the native main text). Folder is prepended to the
    /// filename with a `/` — the relative dir when the scan is recursive, else the containing
    /// folder's name.
    pub(super) fn info_line_parts(&self, meta: &crate::meta::PhotoMeta) -> Vec<String> {
        let mut parts = Vec::new();
        // `rel` is the path relative to the scan root, so split its directory (nested scans)
        // from the file name.
        let (dir, file) = match meta.rel.rsplit_once('/') {
            Some((d, f)) => (Some(d.to_string()), f),
            None => (None, meta.rel.as_str()),
        };
        let name = match (
            self.settings.info_show_folder,
            self.settings.info_show_filename,
        ) {
            (true, true) => match dir.or_else(|| self.info_folder_name()) {
                Some(f) if !f.is_empty() => format!("{f}/{file}"),
                _ => file.to_string(),
            },
            (false, true) => file.to_string(),
            (true, false) => dir.or_else(|| self.info_folder_name()).unwrap_or_default(),
            (false, false) => String::new(),
        };
        if !name.is_empty() {
            parts.push(name);
        } else if let Some(item) = self.displayed_item {
            // A library's photos have no names worth showing. When and where they were taken says
            // more.
            if self.settings.info_show_filename {
                parts.extend(self.library_date_in_line(item));
                parts.extend(self.library_spot(item));
            }
        }
        if self.settings.info_show_resolution {
            // An archive door has no pixels to report — its frame is a 1×1 transparent
            // sentinel (task #105), so `w`/`h` would read `1 × 1`. Its size is the fact
            // that matters, and it rides `PhotoMeta` from `ItemSource::size_hint`
            // (resolved on the scan worker) precisely because this runs on the frame
            // path and may never touch the disk.
            let label = meta.model.as_ref().and_then(|m| m.label.as_ref());
            if self.displayed_item.is_some_and(|i| self.item_is_text(i)) {
                parts.extend(self.text_size_in_line());
            } else if let Some(label) = label {
                parts.push(crate::meta::label_size(label, true));
            } else if let Some(scene) = meta.model.as_ref().and_then(|m| m.scene.as_ref()) {
                // Scene art is as large as its screen, in characters.
                parts.push(format!("{}×{} characters", scene.columns, scene.rows));
            } else if let Some(model) = meta.model.as_ref().filter(|m| m.pict.is_none()) {
                // (A PICT is a picture like any other here: its size in pixels.)
                parts.push(model.geometry.as_ref().map_or_else(
                    || "Embedded preview".to_string(),
                    |g| meta.model_dimensions(g, true),
                ));
            } else {
                match meta.pages {
                    Some(count) => parts.push(self.pdf_position(count, true)),
                    None if meta.codec == "PDF" && self.current_nothing_to_show() => {
                        parts.push("Locked".into())
                    }
                    None => match meta.size {
                        Some(bytes) => parts.push(crate::meta::human_bytes(bytes)),
                        None => {
                            if let (Some((w, h)), _) = self.readout_format(meta) {
                                parts.push(format!("{w}×{h}"));
                            }
                            let song = self.track_facts();
                            let known = song.and_then(crate::track_details::length);
                            // The player may know it before Details has looked.
                            let playing = || self.audio_bar()?.length;
                            let playing = || playing().map(crate::video::format_video_duration);
                            parts.extend(known.or_else(playing));
                        }
                    },
                }
            }
        }
        parts
    }

    /// The immediate containing folder's name — used for the Folder field when `rel` has no
    /// directory of its own (a flat, non-recursive scan). `None` for a source without a real
    /// path on disk (an archive entry).
    fn info_folder_name(&self) -> Option<String> {
        self.current_folder_abs()?
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }

    /// Whether the info readout should show: toggled on (`i`), not suppressed by
    /// `Tab`, and the enabled fields produce some text — an empty pill (all fields
    /// off, or a folder-only field that can't resolve) reads as a bug, so it hides
    /// instead. **The native macOS shell polls this directly** (`CoreModel.swift`)
    /// as its actual show/hide gate — it does not consult `info_line_shown` (that's
    /// the winit HUD rasterizer's own drawn-state bookkeeping) — so `panels.hidden`
    /// belongs here, not just in the HUD-side `refresh_info_line_visibility`.
    pub fn info_line_visible(&self) -> bool {
        // `video_osd` flashes the line as the video seek/step position OSD
        // even when the user's `i` toggle is off (it replaces the position toast).
        // The date going by takes the line's place.
        ((self.info_line && self.date_passing().is_none())
            || self.video_osd.is_some()
            || self.bar_stays())
            && !self.panels.hidden
            && self.info_line_content().is_some_and(|s| !s.is_empty())
    }

    /// A song's controls don't come and go like a film's, since they cover no picture (the owner, task
    /// #179). They're there once it has been played. A film's stay while it's only shown where it was
    /// left. `Tab` hides them, and nothing else does. Karaoke does have a picture, with the words where the controls are, so there it's as with a film.
    pub fn bar_stays(&self) -> bool {
        let karaoke = self.displayed_item.is_some_and(|i| self.is_karaoke(i));
        let parked = self.audio_here().is_some_and(|a| a.parked);
        let song = self.audio_bar().is_some() && (!karaoke || parked);
        song || self.parked_film_is_up()
    }

    /// The info readout's main text (native shell) — `rel · W×H[· Live]`, codec split out so the
    /// shell can pill it separately (like the folder-tree count badges). Each field is gated.
    pub fn info_line_main(&self) -> Option<String> {
        let meta = self.info_meta()?;
        // Note: no "Live" here — the native shell shows the livephoto *symbol* by the codec
        // (`info_line_is_live`) instead of the word. The HUD string (`info_line_content`) keeps
        // the text, since it can't draw a symbol.
        Some(self.info_line_parts(&meta).join(" · "))
    }

    /// Whether the current photo is a Live Photo — the native shell renders the livephoto mark
    /// beside the codec in place of the "Live" text.
    pub fn info_line_is_live(&self) -> bool {
        self.current.is_some()
            && self
                .displayed_item
                .is_some_and(|i| self.is_live_photo(i) || self.library_live_photo(i))
    }

    /// Whether the current photo is in the Shared Library of Apple's Photos, which has a mark there.
    pub fn info_line_is_shared(&self) -> bool {
        self.current.is_some() && self.displayed_item.is_some_and(|i| self.library_shared(i))
    }

    /// Whether the current photo is an animated image (GIF / APNG / animated WebP / AVIF / …) —
    /// the native shell shows a motion mark by the codec. Distinct from a Live Photo, which has
    /// its own mark (`info_line_is_live`).
    pub fn info_line_is_animated(&self) -> bool {
        !self.info_line_is_live() && self.current.is_some() && self.shows_animation()
    }

    /// Whether the displayed item is a video (task 79.9): the info line shows a film
    /// mark by the codec, the way a Live Photo shows the livephoto glyph. Distinct
    /// from `info_line_is_animated` (GIF/APNG) — a video is a `LibraryItemKind::Video`,
    /// not a `PhotoMeta.animated`.
    pub fn info_line_is_video(&self) -> bool {
        self.current.is_some() && self.displayed_item.is_some_and(|i| self.item_is_video(i))
    }

    /// Whether it's a song or a recording, which has a music mark there.
    pub fn info_line_is_audio(&self) -> bool {
        self.current.is_some() && self.displayed_item.is_some_and(|i| self.item_is_audio(i))
    }

    /// The current photo's codec label (e.g. `JPEG`) for the info readout's pill — empty when
    /// the codec field is toggled off (so the shell omits the badge).
    pub fn info_line_codec(&self) -> String {
        if !self.settings.info_show_codec {
            return String::new();
        }
        // A library's own small picture says nothing about the photo's file.
        self.info_meta()
            .map(|m| self.readout_format(&m).1)
            .filter(|codec| !self.stand_in(codec))
            .map(String::from)
            .unwrap_or_default()
    }

    /// The current photo's recovery notice (task #127): a human-readable reason when
    /// the file was **malformed but salvaged** by the decode ladder (e.g. `"Extra
    /// bytes between headers"` for a JPEG a strict decoder rejects). Non-empty means
    /// the details panel should show a "recovered from a damaged file" notice so a
    /// user digging into the file learns the full story; empty means a clean decode
    /// (the shell shows nothing). Reads the displayed photo's cached metadata.
    pub fn recovered_notice(&self) -> String {
        self.current
            .as_ref()
            .and_then(|m| m.recovered.clone())
            .unwrap_or_default()
    }

    /// The displayed item's decode-failure reason (task #127): non-empty when the
    /// current photo could not be decoded by ANY rung of the recovery ladder — a
    /// genuinely corrupt or unsupported file. The shell shows a "can't display this
    /// image" placeholder (with this as the subtitle) instead of leaving a black canvas
    /// and a spinning pie. Empty when the current item decoded (even if only recovered),
    /// or when there is no current item.
    pub fn current_decode_error(&self) -> String {
        self.current_fail_reason()
            .map(|r| r.text.clone())
            .unwrap_or_default()
    }

    /// Whether the displayed item's failure is only information (task #171): a valid file
    /// with nothing to show, such as an OpenSCAD file of values for other designs. The shells
    /// show its placeholder as a note ("Nothing to Show"), not as an error.
    pub fn current_nothing_to_show(&self) -> bool {
        self.current_fail_reason()
            .is_some_and(|r| r.nothing_to_show)
    }

    /// Why there's no picture to read or describe: a file with nothing to show, or a song without
    /// a cover, whose card is only what Details says.
    pub(super) fn no_picture(&self) -> Option<String> {
        if self.current_nothing_to_show() {
            return Some(self.current_decode_error());
        }
        // Its words are text already.
        if self.displayed_item.is_some_and(|i| self.item_is_text(i)) {
            return Some("Only pictures have text to read".into());
        }
        self.song_card().map(|_| NO_COVER.into())
    }

    /// Why nothing can be said about it. A text has words, and a summary is about those.
    pub(super) fn nothing_to_describe(&self) -> Option<String> {
        match self.sums_up_a_text() && !self.current_nothing_to_show() {
            true => None,
            false => self.no_picture(),
        }
    }

    /// Whether Describe is about the words of a text, and not about a picture. A drawing is one, also while its source is on the screen, and so is an `.nfo`
    /// with colour codes.
    pub fn sums_up_a_text(&self) -> bool {
        self.displayed_item.is_some_and(|i| self.item_is_text(i))
    }

    /// Ask is about pictures. Says so for a text, and whether it's one.
    pub(super) fn says_its_a_text(&mut self) -> bool {
        let text = self.displayed_item.is_some_and(|i| self.item_is_text(i));
        if text {
            self.show_toast("Ask is for pictures. Describe sums up a text");
        }
        text
    }

    /// The title of that note: what the file is, when Blaze doesn't support it yet.
    pub fn current_note_title(&self) -> &'static str {
        if self.photo_library_presented() {
            "Apple Photo Library"
        } else {
            "Nothing to Show"
        }
    }

    /// The title of the card for something that can't be shown. A film isn't an image (Armin, 2027-01-02).
    pub fn current_failure_title(&self) -> &'static str {
        if self.current_nothing_to_show() {
            return self.current_note_title();
        }
        let kind = |i| crate::video::item_kind(self.source.as_ref(), i);
        match self.displayed_item.map(kind) {
            Some(crate::video::LibraryItemKind::Video(_)) => "Error Playing Video",
            _ => "Error Displaying Image",
        }
    }

    /// Whether the item on screen is an Apple photo library, seen as a file in its folder. On the Mac its card has a button that
    /// opens the library of the Photos app. Nothing says whether that's this one.
    pub fn photo_library_presented(&self) -> bool {
        self.displayed_item.is_some_and(|item| {
            crate::video::item_kind(self.source.as_ref(), item)
                == crate::video::LibraryItemKind::PhotoLibrary
        })
    }

    /// The Microsoft Store extension the displayed video needs, when its failure is a codec
    /// Windows lacks: the shell's card then offers "Open Microsoft Store".
    pub fn current_store_codec(&self) -> Option<blaze_decode::video::StoreCodec> {
        self.current_fail_reason().and_then(|r| r.store_codec)
    }

    /// Whether the canvas is empty because the displayed item can't be shown: the shell's cue
    /// to draw the placeholder card. Allocation-free, so it can be polled per frame.
    pub fn failure_presented(&self) -> bool {
        self.current.is_none() && self.current_fail_reason().is_some()
    }

    fn current_fail_reason(&self) -> Option<&crate::engine::FailReason> {
        self.displayed_item
            .filter(|i| self.failed.contains(i))
            .and_then(|i| self.failed_reason.get(&i))
    }

    /// The displayed item's bare file name (no path), or empty when nothing is shown.
    /// Used by the "can't display this image" placeholder to name the file (task #127) —
    /// where `current` is `None`, so the placeholder can't read the name from there.
    pub fn current_file_name(&self) -> String {
        self.displayed_item
            .map(|i| crate::engine::file_name_of(self.source.name(i)))
            .unwrap_or_default()
    }

    /// A change-detection snapshot of the natively-drawn info readout — `(main, codec, live,
    /// animated)` when visible, `None` when hidden. The tick diffs it so a native info line
    /// re-pulls on a real content change (a photo swap), never per tick. Alignment/opacity
    /// changes come through `apply_settings` → `emit_panels_changed`.
    pub fn info_line_snapshot(&self) -> Option<(String, String, bool, bool)> {
        self.info_line_visible().then(|| {
            (
                self.info_line_main().unwrap_or_default(),
                self.info_line_codec(),
                self.info_line_is_live(),
                self.info_line_is_animated(),
            )
        })
    }

    pub fn show_info_line(&mut self) {
        // Native shell draws the line — just track the toggle state; no HUD raster / colliders.
        if self.native_info {
            self.info_line_shown = self.info_meta().is_some();
            self.info_line_item = self.displayed_item;
            return;
        }
        let Some(hud) = self.hud.as_ref() else {
            return;
        };
        let Some(text) = self.info_line_content() else {
            return;
        };
        let px = (15.0 * self.viewport.scale_factor).max(8.0);
        let pad = (7.0 * self.viewport.scale_factor).round().max(2.0) as u32;
        let theme = hud.theme();
        let info_bg = theme.bg_for_opacity(self.settings.panel_opacity);
        // While a video session is live on the displayed item, the line gains its
        // playback row (`0:42 ▰▰▰▱▱ 9:01`, task #79 — owner design): one block,
        // one `i` toggle, the bar filling whatever width the summary establishes.
        let Some((bitmap, w, h)) = (match self.video_progress_row() {
            Some(row) => hud.render_panel_progress(&text, &row, px, pad, info_bg),
            None => hud.render_panel(&text, px, pad, info_bg),
        }) else {
            return;
        };
        let margin = self.overlay_margin();
        let align = self.info_line_halign();
        if let Some(a) = self.renderer.as_mut() {
            a.set_info_line(Some((&bitmap, w, h)), margin, align);
        }
        self.info_line_shown = true;
        self.info_line_item = self.displayed_item;
        self.info_line_w = w;
        self.info_line_h = h;
        self.replace_colliders(); // re-lift the panel / re-cap the tree if they overlap
    }

    /// Clear the info-line layer and drop any reservation it was causing.
    pub fn hide_info_line(&mut self) {
        // Native shell: nothing to tear down — just clear the tracking state.
        if self.native_info {
            self.info_line_shown = false;
            self.info_line_item = None;
            return;
        }
        if let Some(a) = self.renderer.as_mut() {
            a.set_info_line(None, 0, blaze_render::HAlign::Right);
        }
        self.info_line_shown = false;
        self.info_line_item = None;
        self.info_line_w = 0;
        self.info_line_h = 0;
        self.replace_colliders();
    }

    /// Re-place the layers that reserve space against the info line — the rich panel
    /// (lifts) and the folder tree (caps its height) — after the line's presence,
    /// size, or alignment changed. The toast re-reads the reserve on its next build
    /// (it's transient). A redraw covers the case where nothing needed re-placing.
    fn replace_colliders(&mut self) {
        if self.overlay_shown {
            self.show_overlay();
        }
        if self.folder_tree_panel.is_some() {
            self.folder_tree_sig = None; // force a rebuild at the new tree height budget
        }
        if !self.overlay_shown {
            self.draw();
        }
    }

    /// Corner inset (physical px) for the info/EXIF/help panel. Scales with the
    /// surface's short edge so a fixed gap doesn't look jammed against the corner on a
    /// huge fullscreen display (#3), with a DPI-scaled floor for small windows. Read
    /// fresh on every (re)show, so toggling between window sizes always re-spaces it.
    pub fn overlay_margin(&self) -> u32 {
        let short_edge = self
            .fit
            .map(|f| f.max_width.min(f.max_height))
            .unwrap_or(800) as f32;
        let floor = 10.0 * self.viewport.scale_factor;
        (short_edge * 0.015).max(floor).round().max(1.0) as u32
    }

    /// Hide the rich panel (clears the overlay quad). The info line, a separate
    /// layer, is untouched.
    pub fn hide_overlay(&mut self) {
        if let Some(a) = self.renderer.as_mut() {
            a.set_overlay(None, 0, 0);
        }
        self.overlay_shown = false;
        self.overlay_item = None;
        self.draw();
    }

    /// The pre-formatted shortcut hint for an action's primary binding (empty if unbound) — the
    /// macOS symbol form (`⇧ O`) on macOS, the spelled-out form (`Shift+O`) elsewhere. Drives the
    /// open-screen buttons' shortcut hints, so they reflect any shortcut the user remapped in
    /// Settings.
    pub fn shortcut_for(&self, action: Action) -> String {
        self.keymap
            .bindings_for(action)
            .first()
            .map(|c| c.shortcut_label())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{five_photos, photos_named, test_core, Window};
    use crate::contract::CoreEvent;
    use crate::Viewport;

    #[test]
    fn info_line_fields_respect_the_settings_toggles() {
        use crate::meta::PhotoMeta;
        let mut core = test_core();
        core.current = Some(PhotoMeta {
            rel: "folder/photo.jpg".to_string(),
            w: 4032,
            h: 3024,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        });
        core.info_line = true;

        // Default fields (folder off, filename/resolution/codec on): the file NAME only, not
        // the relative dir.
        assert_eq!(
            core.info_line_content().as_deref(),
            Some("photo.jpg · 4032×3024 · JPEG")
        );
        assert_eq!(
            core.info_line_main().as_deref(),
            Some("photo.jpg · 4032×3024")
        );
        assert_eq!(core.info_line_codec(), "JPEG");
        assert!(core.info_line_visible());

        // Folder on → the relative dir is prepended to the file name with a `/`.
        core.settings.info_show_folder = true;
        assert_eq!(
            core.info_line_content().as_deref(),
            Some("folder/photo.jpg · 4032×3024 · JPEG")
        );
        // Folder on, filename off → just the folder.
        core.settings.info_show_filename = false;
        assert_eq!(
            core.info_line_content().as_deref(),
            Some("folder · 4032×3024 · JPEG")
        );
        core.settings.info_show_filename = true;
        core.settings.info_show_folder = false;

        // Codec off → dropped from the string, and the pill accessor goes empty (folder is
        // back off, so it's the file name alone again).
        core.settings.info_show_codec = false;
        assert_eq!(
            core.info_line_content().as_deref(),
            Some("photo.jpg · 4032×3024")
        );
        assert_eq!(core.info_line_codec(), "");

        // Filename off too → only the resolution remains.
        core.settings.info_show_filename = false;
        assert_eq!(core.info_line_content().as_deref(), Some("4032×3024"));
        assert_eq!(core.info_line_main().as_deref(), Some("4032×3024"));

        // All fields off → the line hides (empty-pill guard) even though `i` is on.
        core.settings.info_show_resolution = false;
        assert!(!core.info_line_visible());
    }

    #[test]
    fn recovered_notice_surfaces_a_malformed_files_reason() {
        use crate::meta::PhotoMeta;
        let mut core = test_core();
        // A clean decode carries no reason → the details panel shows no notice.
        core.current = Some(PhotoMeta {
            rel: "trip/clean.jpg".to_string(),
            w: 4032,
            h: 3024,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        });
        assert_eq!(core.recovered_notice(), "");

        // A malformed-but-recovered decode carries the reason → the notice shows it.
        core.current = Some(PhotoMeta {
            rel: "trip/ticket.jpg".to_string(),
            w: 4864,
            h: 3616,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: Some("Extra bytes between headers".to_string()),
            taken: None,
            song: None,
            karaoke: false,
        });
        assert_eq!(core.recovered_notice(), "Extra bytes between headers");

        // No current photo → empty (no panic).
        core.current = None;
        assert_eq!(core.recovered_notice(), "");
    }

    #[test]
    fn the_details_panel_shows_a_recovery_notice_for_a_malformed_file() {
        use crate::meta::PhotoMeta;
        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("trip/ticket.jpg")]));
        core.displayed_item = Some(0);
        core.current = Some(PhotoMeta {
            rel: "trip/ticket.jpg".to_string(),
            w: 4864,
            h: 3616,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: Some("Extra bytes between headers".to_string()),
            taken: None,
            song: None,
            karaoke: false,
        });

        // A recovered file gets a "Recovered" row naming the reason, right in Details.
        let rows = core.details_panel().rows;
        assert!(
            rows.iter().any(|r| matches!(r,
                DetailRow::Pair { label, value }
                    if label == "Recovered" && value.contains("Extra bytes between headers"))),
            "a recovered file must show the notice row; got {rows:?}"
        );

        // A clean decode (no reason) shows no such row.
        core.current.as_mut().unwrap().recovered = None;
        let clean = core.details_panel().rows;
        assert!(
            !clean
                .iter()
                .any(|r| matches!(r, DetailRow::Pair { label, .. } if label == "Recovered")),
            "a clean file must not show a Recovered row; got {clean:?}"
        );
    }

    /// `info_line_visible()` is what the **native macOS shell** actually polls
    /// (`CoreModel.swift`) to show/hide its SwiftUI info-line view — unlike the
    /// winit HUD path, it never looks at `info_line_shown`. So `Tab` must suppress
    /// it here directly, or the native line ignores Tab-hide entirely.
    #[test]
    fn info_line_visible_respects_tab_hidden() {
        use crate::meta::PhotoMeta;
        let mut core = test_core();
        core.current = Some(PhotoMeta {
            rel: "a.jpg".to_string(),
            w: 100,
            h: 100,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        });
        core.info_line = true;
        assert!(core.info_line_visible());

        core.dispatch_action(Action::TogglePanels); // Tab: the line alone counts as open
        assert!(core.panels.hidden);
        assert!(
            !core.info_line_visible(),
            "the native shell's actual gate must hide too"
        );
        assert!(core.info_line, "…without turning the toggle off");

        core.dispatch_action(Action::TogglePanels); // Tab again reveals
        assert!(!core.panels.hidden);
        assert!(core.info_line_visible());
    }

    /// Explorer and the Recycle Bin are Windows'. Linux had them in the list of shortcuts and in Help until 2026-12-30.
    #[test]
    fn only_windows_has_its_own_words() {
        let core = test_core();
        let help = core.help_panel().sections;
        let rows = help.into_iter().flat_map(|s| s.rows).map(|(what, _)| what);
        let labels = Action::ALL.iter().map(|a| a.label().to_string());
        let all: Vec<String> = rows.chain(labels).collect();
        let theirs = |w: &&String| w.contains("Explorer") || w.contains("Recycle Bin");
        let found: Vec<&String> = all.iter().filter(theirs).collect();
        assert_eq!(!found.is_empty(), cfg!(windows), "{found:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn help_explains_how_to_pan_over_pdf_text() {
        let core = test_core();
        let help = core.help_panel();
        assert!(help
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .any(|(label, gesture)| label.contains("Pan over PDF text") && gesture == "⌥ Drag"));
    }

    #[test]
    fn documentation_is_an_explicit_host_command_separate_from_local_help() {
        let mut core = test_core();
        core.native_help = true;
        let docs = Action::from_id("documentation").expect("documentation menu command");
        assert!(crate::keymap::Keymap::defaults()
            .bindings_for(docs)
            .is_empty());
        core.dispatch_action(Action::Help);
        assert!(core.help_panel_visible());
        assert!(!core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))));
        core.effects.clear();
        core.dispatch_action(docs);
        assert!(
            matches!(core.effects.as_slice(), [contract::CoreEffect::ShellFlowAction(a)] if *a == docs)
        );
        assert!(core.help_panel_visible());
    }

    #[test]
    fn chapter_shortcuts_in_help_follow_the_keymap() {
        let mut core = test_core();
        core.keymap
            .merge_toml("[keys]\nchapter_prev = 'F5'\nchapter_next = 'F6'");
        let help = core.help_panel();
        let playback = help
            .sections
            .iter()
            .find(|s| s.title == "Playback")
            .unwrap();
        for (label, key) in [("Previous chapter", "F5"), ("Next chapter", "F6")] {
            assert!(playback.rows.iter().any(|(l, k)| l == label && k == key));
        }
    }

    #[test]
    fn native_help_suppresses_the_hud_and_signals_visibility() {
        let mut core = test_core();
        core.native_help = true;
        // Opening Help does not rasterize a HUD overlay (the shell draws it).
        core.dispatch_action(Action::Help);
        assert!(core.panels.help, "Help is open in the model");
        assert!(!core.overlay_shown, "…but nothing is rasterized to the HUD");
        assert!(
            core.help_panel_visible(),
            "the native Help view should show"
        );
        // A tick emits the PanelsChanged marker on the show transition.
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "the tick signals the host to re-pull the panel model"
        );
        // Tab-hide hides the native view without closing it; a tick re-signals.
        core.dispatch_action(Action::TogglePanels);
        assert!(core.panels.help && core.panels.hidden);
        assert!(!core.help_panel_visible(), "hidden → the native view hides");
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)));
    }

    #[test]
    fn native_inspector_suppresses_the_hud_and_signals_on_tab_and_content() {
        use crate::overlay::InspectorTab;
        use crate::panels::InspectorSnapshot;
        let mut core = test_core();
        core.native_inspector = true;
        // Closed → not visible, no snapshot.
        assert!(!core.inspector_panel_visible());
        // Open the Details tab: visible, and the tick signals the host.
        core.panels.open_inspector(InspectorTab::Details);
        assert!(core.inspector_panel_visible());
        assert!(matches!(
            core.inspector_snapshot(),
            InspectorSnapshot::Details(_)
        ));
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "opening the Inspector signals the host"
        );
        // Switching tabs changes the snapshot → re-signals.
        core.panels.open_inspector(InspectorTab::Text);
        assert!(matches!(
            core.inspector_snapshot(),
            InspectorSnapshot::Text(_)
        ));
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "a tab switch re-signals"
        );
        // Tab-hidden → not visible (the master switch wins).
        core.panels.hidden = true;
        assert!(!core.inspector_panel_visible());
        // Winit (native_inspector off) never treats it as native-visible.
        core.panels.hidden = false;
        core.native_inspector = false;
        assert!(!core.inspector_panel_visible());
    }

    #[test]
    fn winit_keeps_help_on_the_hud_no_native_signal() {
        // With native_help off (the winit shell), Help is a HUD panel and never a
        // native-visible one, and the marker never fires.
        let mut core = test_core();
        core.dispatch_action(Action::Help);
        assert!(core.panels.help);
        assert!(
            !core.help_panel_visible(),
            "no native presentation on winit"
        );
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(!core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)));
    }

    #[test]
    fn info_line_reserve_follows_the_horizontal_overlap() {
        let mut core = test_core();
        core.viewport = Viewport {
            width: 1000,
            height: 800,
            scale_factor: 1.0,
        };
        core.info_line_shown = true;
        core.info_line_w = 300;
        core.info_line_h = 30;
        let m = core.overlay_margin() as f32;
        // Panel spans for a right-anchored Inspector and a left-anchored tree — narrow
        // columns near the edges, so a short centered line clears both.
        let right_panel = (1000.0 - m - 200.0, 1000.0 - m); // bottom-right, 200px wide
        let left_tree = (m, m + 200.0); // top-left, 200px column

        // Right-aligned line: overlaps the right panel, clears the left tree.
        core.settings.info_line_align = settings::InfoLineAlign::Right;
        assert!(core.info_line_reserve_for(right_panel.0, right_panel.1) > 0);
        assert_eq!(core.info_line_reserve_for(left_tree.0, left_tree.1), 0);

        // Left-aligned line: overlaps the tree, clears the right panel.
        core.settings.info_line_align = settings::InfoLineAlign::Left;
        assert!(core.info_line_reserve_for(left_tree.0, left_tree.1) > 0);
        assert_eq!(core.info_line_reserve_for(right_panel.0, right_panel.1), 0);

        // Narrow, short centered line: reaches neither corner.
        core.settings.info_line_align = settings::InfoLineAlign::Center;
        core.info_line_w = 200;
        assert_eq!(core.info_line_reserve_for(left_tree.0, left_tree.1), 0);
        assert_eq!(core.info_line_reserve_for(right_panel.0, right_panel.1), 0);

        // The narrow-window case the owner flagged: a wide centered line (a long
        // filename spanning most of the width) overlaps BOTH corner panels.
        core.info_line_w = 900;
        assert!(
            core.info_line_reserve_for(left_tree.0, left_tree.1) > 0,
            "a wide centered line reaches the left tree"
        );
        assert!(
            core.info_line_reserve_for(right_panel.0, right_panel.1) > 0,
            "…and the right panel too"
        );

        // Hidden line reserves nothing regardless of alignment.
        core.info_line_shown = false;
        assert_eq!(core.info_line_reserve_for(left_tree.0, left_tree.1), 0);
        assert_eq!(core.info_line_reserve_for(right_panel.0, right_panel.1), 0);
    }

    #[test]
    fn show_image_text_toggles_the_panel_mode() {
        let mut core = test_core();
        core.dispatch_action(Action::ShowImageText);
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Text),
            "T opens the Inspector on Text"
        );
        core.dispatch_action(Action::ShowImageText);
        assert_eq!(core.panels.inspector, None, "T again closes it");
        // The basic `i` line is now fully independent (task #54 decouple): pressing
        // `i` while the Text panel is open turns the line on WITHOUT closing the
        // panel — they coexist, the line sitting below the panel.
        core.dispatch_action(Action::ShowImageText);
        core.dispatch_action(Action::Info);
        assert!(core.info_line, "i turns the line on");
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Text),
            "…and the Text panel stays open — no longer mutually exclusive"
        );
        assert_eq!(core.slot_content(), Some(SlotContent::Text));
    }

    /// The Mac's Thumbnails panel once stayed up after Tab: nothing had told the window.
    #[test]
    fn the_window_hears_of_every_panel_that_comes_or_goes() {
        let mut core = test_core();
        core.rebuild_playlist(five_photos(), "photos".into(), None, false, 0);
        core.displayed_item = Some(0);
        let mut window = Window::of(&mut core);
        window.tab_works_with_any_panels(&mut core);
        window.any_order_works(&mut core);
    }

    #[test]
    fn tab_hides_and_panel_toggles_reveal() {
        let mut core = test_core();
        core.dispatch_action(Action::TogglePanels);
        assert!(!core.panels.hidden, "Tab with nothing open is a no-op");
        core.dispatch_action(Action::ShowImageText);
        core.dispatch_action(Action::TogglePanels);
        assert!(core.panels.hidden, "Tab hides…");
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Text),
            "…without closing"
        );
        assert_eq!(core.slot_content(), None, "hidden panels draw nothing");
        // T while hidden reveals and keeps the panel open — never closes.
        core.dispatch_action(Action::ShowImageText);
        assert!(!core.panels.hidden);
        assert_eq!(core.panels.inspector, Some(InspectorTab::Text));
        // `hidden` is one master flag shared with the basic line (task #54 follow-up):
        // `i` while Tab-hidden follows the same reveal rule as `T`/Help/tree — it
        // reveals everything (not just the line) and only ever ends up shown.
        core.dispatch_action(Action::TogglePanels);
        assert!(core.panels.hidden);
        core.dispatch_action(Action::Info);
        assert!(core.info_line, "i turns the line on…");
        assert!(
            !core.panels.hidden,
            "…and reveals the rest too — same shared flag as Tab"
        );
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Text),
            "the Text panel comes back with it"
        );
    }

    #[test]
    fn describe_image_toggles_the_panel_mode() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        // Pre-cache so `D` is a pure toggle (no worker/network kicked).
        core.descriptions
            .insert(0, Ok("A cat on a sofa.".to_string()));
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Describe),
            "D opens the Inspector on Describe"
        );
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(core.panels.inspector, None, "D again closes it");
        // The basic line is independent — `i` while Describe is open turns the line
        // on and the panel stays (task #54 decouple).
        core.dispatch_action(Action::DescribeImage);
        core.dispatch_action(Action::Info);
        assert!(core.info_line);
        assert_eq!(core.panels.inspector, Some(InspectorTab::Describe));
        assert_eq!(core.slot_content(), Some(SlotContent::Describe));
    }

    /// A door reports its **size** where a photo reports dimensions — its frame is a 1×1
    /// sentinel, so `1 × 1` would be the alternative. The size rides `PhotoMeta` from the
    /// scan worker precisely because this runs on the frame path.
    #[test]
    fn the_info_line_reports_a_size_for_a_door_and_dimensions_for_a_photo() {
        let core = test_core();
        let door = crate::meta::PhotoMeta {
            rel: "album.zip".to_string(),
            w: 1,
            h: 1,
            size: Some(271_000_000),
            codec: "ZIP",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        };
        let parts = core.info_line_parts(&door);
        assert!(parts.contains(&"271 MB".to_string()), "{parts:?}");
        assert!(
            !parts.iter().any(|p| p.contains('×')),
            "never print 1 × 1: {parts:?}"
        );

        let photo = crate::meta::PhotoMeta {
            rel: "a.jpg".to_string(),
            w: 4032,
            h: 3024,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        };
        let parts = core.info_line_parts(&photo);
        assert!(parts.contains(&"4032×3024".to_string()), "{parts:?}");
    }
    #[test]
    fn a_failed_decode_surfaces_a_cant_display_error_in_details() {
        let mut core = test_core();
        core.source = photos_named(&["dead.jpg"]);
        core.playlist = Playlist::new(1, 0);
        core.displayed_item = Some(0);
        // The state after every rung of the ladder failed: item in `failed`, its reason
        // recorded, and `current` cleared by `present_failed`.
        core.failed.insert(0);
        core.failed_reason.insert(0, "No more bytes".into());
        core.current = None;

        assert_eq!(core.current_decode_error(), "No more bytes");
        assert_eq!(core.current_failure_title(), "Error Displaying Image");
        let rows = core.details_panel().rows;
        assert!(
            rows.iter().any(|r| matches!(r,
                DetailRow::Pair { label, value }
                    if label == "Error" && value.contains("No more bytes"))),
            "a failed file must show a can't-display Error row; got {rows:?}"
        );

        // A healthy displayed item reports no error (the placeholder stays hidden).
        core.failed.remove(&0);
        core.failed_reason.remove(&0);
        assert_eq!(core.current_decode_error(), "");
    }

    /// A video whose poster failed for a codec Windows lacks explains which Microsoft Store
    /// extension adds it, and the card can offer its page. Any other failure offers none.
    #[test]
    fn a_missing_store_codec_card_names_the_extension() {
        let mut core = test_core();
        core.source = photos_named(&["iphone.mov", "broken.mov"]);
        core.playlist = Playlist::new(2, 0);
        let missing =
            blaze_decode::DecodeError::Corrupt(blaze_decode::video::missing_codec_error("HEVC"));
        let broken = blaze_decode::DecodeError::Corrupt("Media Foundation: bad header".into());
        for (item, why) in [(0, &missing), (1, &broken)] {
            core.failed.insert(item);
            core.failed_reason
                .insert(item, crate::engine::fail_reason(why));
        }
        core.present_failed(0);
        let codec = core.current_store_codec().expect("HEVC is a Store codec");
        assert_eq!(codec.extension, "HEVC Video Extensions");
        assert_eq!(
            codec.store_url(),
            "ms-windows-store://pdp/?ProductId=9NMZLZ57R3T7"
        );
        let reason = core.current_decode_error();
        assert!(reason.starts_with("This video uses HEVC,"), "{reason}");
        assert!(core.failure_presented());

        core.present_failed(1);
        assert_eq!(core.current_store_codec(), None);
        assert!(core.current_decode_error().contains("bad header"));
    }

    /// A valid file with nothing to show (an OpenSCAD file of values for other designs, task
    /// #171) is a note, not an error: in Details, in the flag the shells read, and in the title.
    #[test]
    fn a_file_with_nothing_to_show_is_a_note_not_an_error() {
        let mut core = test_core();
        core.source = photos_named(&["params.scad"]);
        core.playlist = Playlist::new(1, 0);
        core.failed.insert(0);
        let why = blaze_decode::DecodeError::NothingToShow("It draws nothing by itself.".into());
        core.failed_reason
            .insert(0, crate::engine::fail_reason(&why));
        core.present_failed(0);

        assert_eq!(core.current_decode_error(), "It draws nothing by itself.");
        assert!(core.failure_presented(), "a note still needs its card");
        assert!(core.current_nothing_to_show());
        let rows = core.details_panel().rows;
        assert!(
            rows.iter().any(|r| matches!(r,
                DetailRow::Pair { label, value }
                    if label == "Note" && value == "It draws nothing by itself.")),
            "{rows:?}"
        );
        assert!(!rows
            .iter()
            .any(|r| matches!(r, DetailRow::Pair { label, .. } if label == "Error")));
        let title = core.effects.iter().rev().find_map(|e| match e {
            crate::contract::CoreEffect::SetTitle(t) => Some(t.clone()),
            _ => None,
        });
        assert_eq!(title.as_deref(), Some("params.scad (1/1)"));

        // A real failure is still an error.
        core.failed_reason.insert(0, "No more bytes".into());
        assert!(!core.current_nothing_to_show());
    }

    #[test]
    fn native_open_suppresses_the_hud_and_signals() {
        let mut core = test_core(); // headless → empty source
        core.native_open = true;
        assert!(
            core.open_panel_visible(),
            "an empty deck shows the native welcome surface"
        );
        // show_open_hint must not rasterize a HUD panel (so its buttons are never
        // hit-tested beneath a native panel — the cursor fix).
        core.show_open_hint();
        // A tick signals the host on the visibility transition.
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "the empty-state visibility change signals the host"
        );
        // With native_open off (winit), the same deck is not a native-visible panel.
        core.native_open = false;
        assert!(!core.open_panel_visible());
    }
}
