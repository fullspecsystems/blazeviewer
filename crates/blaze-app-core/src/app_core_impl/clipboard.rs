//! **Clipboard and reveal** — the `AppCore` methods behind Copy Image, Copy Path, Copy
//! Details and Reveal in Finder/Explorer (task #125).
//!
//! A *topic*, not a subsystem: these have no owned state and no logic module of their own,
//! just a handful of `AppCore` methods that gather what the user asked for and hand it to a
//! shell effect. `docs/where-code-goes.md` allows exactly this — a topic gets an
//! `app_core_impl/` file without inventing a sibling module to pair with.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::media_details::{DetailsCopy, ProbeState};

const UNREADABLE: &str = "Can't read this file";

impl AppCore {
    /// Copy the current photo to the OS clipboard (`Ctrl+C` / Edit ▸ Copy, task #27).
    ///
    /// The worker captures the full-size source, including its colour when the
    /// clipboard supports it. Snapshots and PDF pages offer only the rendered image.
    pub fn copy_image(&mut self) {
        if self.reject_locked_pdf() || self.next_not_shown_yet() {
            return;
        }
        if let Some(item) = self.displayed_item {
            let frame = self.frame_target(item);
            let rot = self.capture_rotation(item, &frame);
            if frame.is_still() && self.run_errand(item, crate::library_fetch::Errand::Copy(rot)) {
                return;
            }
            self.copy_frame(item, frame);
        }
    }

    /// Copy the current photo's **file path** to the clipboard as text (Shift+Ctrl+C /
    /// Edit ▸ Copy File Path; ⇧⌘C on macOS). The full path for a filesystem source, or
    /// the disc folder for a Blu-ray feature, the document path for a PDF page,
    /// or the entry name for an archive. An explicit user
    /// command — never the view path. Uses the cross-platform text clipboard (arboard),
    /// separate from the image clipboard (`clipboard.rs`).
    pub fn copy_path(&mut self) {
        let Some(item) = self.displayed_item else {
            return; // empty state — nothing to copy
        };
        if self.source.remote() {
            self.show_toast("Photos in a library don't have a file path");
            return;
        }
        // A page has no editable path. Copy the PDF's path without making pages
        // targets for file commands.
        // A PDF from an archive has no path of its own: its pages copy the entry's name, as
        // the entry itself does.
        let entry = self.archive_pdf_entry().map(|(_, entry)| entry);
        let path = self.reveal_path();
        let text = match path {
            Some(p) => p.to_string_lossy().into_owned(),
            None => entry.unwrap_or(self.source.name(item)).to_string(),
        };
        // A specific toast: it copies the **full path**, so "Copied file path" (not the bare
        // file name the shell's single-line fallback would show, which read as a name copy).
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text {
                text,
                toast: Some("Copied file path".to_string()),
            },
        ));
    }

    /// A Blu-ray feature represents the folder containing BDMV, even if the
    /// scan started inside BDMV. Never give file edits the folder or stream.
    fn reveal_path(&self) -> Option<&Path> {
        let item = self.displayed_item?;
        self.source
            .path(item)
            .or_else(|| self.source.feature(item)?.disc_root())
            .or_else(|| {
                self.source.page(item)?;
                if self.archive_pdf_entry().is_some() {
                    return None;
                }
                self.source.container()
            })
    }

    /// The library's own name for the photo on screen.
    fn library_photo(&self) -> Option<&str> {
        let item = self.displayed_item.filter(|_| self.source.remote())?;
        self.source.stable_id(item)
    }

    pub fn can_reveal(&self) -> bool {
        self.reveal_path().is_some() || self.library_photo().is_some()
    }

    /// Quick Sort and Delete require an individual file. For one in a photo library they stay
    /// on, so that using them says why nothing happens (and Quick Sort may only be copying).
    pub fn can_modify_file(&self) -> bool {
        self.displayed_item
            .and_then(|item| self.source.path(item))
            .is_some_and(|p| !blaze_source::is_photo_library(p))
    }

    /// Ask the shell to select the file or disc folder in its parent, or to show a library's photo
    /// in Photos.
    pub fn reveal_in_file_manager(&mut self) {
        if let Some(photo) = self.library_photo().map(str::to_owned) {
            self.effects.push(contract::CoreEffect::ShowInPhotos(photo));
            return;
        }
        match self.reveal_path() {
            Some(p) => self
                .effects
                .push(contract::CoreEffect::RevealPath(p.to_path_buf())),
            None => self.show_toast("Nothing to reveal"),
        }
    }

    /// **Copy EXIF data** (context menu): copy the displayed photo's metadata to the
    /// clipboard as text — the same facts the full-EXIF panel shows (filename, dimensions,
    /// codec, exact byte size, and every non-blob EXIF tag), read on-demand from RAM
    /// (privacy #2). Unlike the panel, this is *not* truncated to the screen — it copies the
    /// full set. The platform clipboard write is the shell's job (`WriteClipboard`).
    pub fn copy_image_details(&mut self) {
        let Some(item) = self.displayed_item else {
            self.show_toast("Nothing to copy");
            return;
        };
        // The file may still be being read (tasks 98.6, #312). Copying now would hand the user a
        // table with rows missing, so it's done when they're there.
        self.ask_for_copy(item, DetailsCopy::Details);
    }

    /// Copy the details of `item` as they're known. `gone`: nobody can look at its file any more, so they're from before.
    pub(super) fn copy_known_details(&mut self, item: usize, gone: bool) {
        let toast = match gone {
            true => "Copied details. The file can't be read now",
            false => "Copied details",
        };
        // A library's photo often has no name.
        let name = file_name_of(self.source.name(item)).to_string();
        if self.item_is_audio(item) {
            let rows = self.track_rows(item);
            let details = crate::panels::DetailsPanel { rows }.copy_text();
            self.effects.push(contract::CoreEffect::WriteClipboard(
                contract::ClipboardPayload::Text {
                    text: format!("{name}\n{details}"),
                    toast: Some(toast.to_string()),
                },
            ));
            return;
        }
        let mut lines: Vec<String> = Some(name).filter(|n| !n.is_empty()).into_iter().collect();
        let nothing_yet = lines.len();
        for row in self.library_rows(item) {
            if let DetailRow::Pair { label, value } = row {
                lines.push(format!("{label}: {value}"));
            }
        }
        if let Some(meta) = &self.current {
            if let Some(model) = &meta.model {
                lines.extend(
                    self.model_fields(item, meta, model)
                        .into_iter()
                        .map(|(label, value)| format!("{label}: {value}")),
                );
            } else {
                let (dimensions, codec) = self.readout_format(meta);
                if let Some(count) = meta.pages {
                    let key = if self.source.page(item).is_some() {
                        "Page"
                    } else {
                        "Pages"
                    };
                    lines.push(format!("{key}: {}", self.pdf_position(count, false)));
                } else if let Some((w, h)) = dimensions {
                    lines.push(format!("Dimensions: {w} × {h}"));
                }
                if !self.stand_in(&codec) {
                    lines.push(format!("Codec: {}", codec.to_uppercase()));
                }
            }
        }
        if let Some(details) = self.exif_cache.get(&item) {
            if let Some(size) = details.file_size() {
                lines.push(format!("File Size: {} bytes", hud::format_thousands(size)));
            }
            // The Generation block (task #137), from the same builder the panel
            // uses — this is a separate copy path, so sharing the derivation is
            // what stops the two disagreeing about the same file, including the
            // order the rows come in.
            if let Some(gen) = &details.gen {
                for row in crate::genmeta::detail_rows(gen) {
                    lines.push(match row {
                        DetailRow::Span { text, .. } | DetailRow::Section { text, .. } => text,
                        DetailRow::Pair { label, value } => format!("{label}: {value}"),
                        DetailRow::Note { label, text } => format!("{label}: {text}"),
                        DetailRow::Body { text } => text,
                    });
                }
            }
            for (tag, val) in &details.fields {
                // Skip binary blobs (Apple MakerNote/Padding) that render as meaningless hex.
                if !blaze_decode::pdf::is_pdf(self.source.name(item)) && is_exif_blob(tag, val) {
                    continue;
                }
                lines.push(format!("{tag}: {val}"));
            }
            // The audio/subtitle tracks (task #98) — the same rows the panel shows, so
            // "Copy Image Details" and the panel can't disagree about the same file.
            if let Some(catalog) = &details.media {
                for row in crate::tracks::track_rows(catalog, details.has_audio) {
                    lines.push(match row {
                        DetailRow::Span { text, .. } | DetailRow::Section { text, .. } => text,
                        DetailRow::Pair { label, value } => format!("{label}: {value}"),
                        DetailRow::Note { label, text } => format!("{label}: {text}"),
                        // Track rows never produce these, but the match stays
                        // exhaustive so a new row kind is a compile error here
                        // rather than a silently dropped line.
                        DetailRow::Body { text } => text,
                    });
                }
            }
        }
        let details = self.exif_cache.get(&item);
        let unread = details.is_some_and(|d| d.probe_state == ProbeState::Failed);
        // Only the filename line means there was nothing worth copying.
        if lines.len() == nothing_yet {
            self.show_toast(if unread { UNREADABLE } else { "No EXIF data" });
            return;
        }
        // Whoever reads this later has to know that there may be more.
        lines.extend(details.and_then(super::meta::missing).map(str::to_string));
        let toast = match unread {
            true => "Copied what's known. The file can't be read",
            false => toast,
        };
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text {
                text: lines.join("\n"),
                toast: Some(toast.to_string()),
            },
        ));
    }

    /// Whether an AI tool made this image, or a word on why nobody can say.
    fn is_generated(&mut self, item: usize) -> bool {
        let details = self.exif_cache.get(&item);
        if details.is_some_and(|d| d.gen.is_some()) {
            return true;
        }
        let unread = details.is_some_and(|d| d.probe_state == ProbeState::Failed);
        self.show_toast(match unread {
            true => UNREADABLE,
            false => "No generation metadata",
        });
        false
    }

    /// **Copy generation prompt** (task #137): the positive prompt of an AI-generated
    /// image, which is the one line people actually want to paste.
    ///
    /// Refuses *with the reason* when the workflow assembled the prompt instead of
    /// storing it — there is genuinely no text to give, and a silent "nothing
    /// copied" would read as a bug rather than as a fact about the file.
    pub fn copy_generation_prompt(&mut self) {
        let Some(item) = self.displayed_item else {
            self.show_toast("Nothing to copy");
            return;
        };
        self.ask_for_copy(item, DetailsCopy::Prompt);
    }

    pub(super) fn copy_known_prompt(&mut self, item: usize) {
        if !self.is_generated(item) {
            return;
        }
        let Some(gen) = self.exif_cache.get(&item).and_then(|d| d.gen.as_ref()) else {
            return;
        };
        match gen.positive.as_ref() {
            Some(p) => match (&p.text, p.unresolved_reason()) {
                (Some(text), _) => {
                    let text = text.clone();
                    self.effects.push(contract::CoreEffect::WriteClipboard(
                        contract::ClipboardPayload::Text {
                            text,
                            toast: Some("Copied prompt".to_string()),
                        },
                    ));
                }
                (None, Some(why)) => self.show_toast(&format!("No prompt: {why}")),
                (None, None) => self.show_toast("No prompt in this image"),
            },
            None => self.show_toast("No prompt in this image"),
        }
    }

    /// **Copy generation data** (task #137): the raw payload — a ComfyUI workflow
    /// graph or an Automatic1111 parameters block — **byte-for-byte**, so it pastes
    /// back into the tool that made it.
    ///
    /// Two deliberate choices:
    ///
    /// - **Verbatim, never re-serialized.** Pretty-printing would reorder keys and
    ///   change bytes; the point of this command is fidelity, and a round-trip that
    ///   is merely equivalent is not what someone reloading a workflow wants.
    /// - **Re-read from the file.** The parsed facts are cached, the payload is not:
    ///   holding 24 KB of graph per item would cost ~140 MB across a 5,000-image
    ///   deck for something almost never asked for. This is an explicit, infrequent
    ///   command, so paying one read here, on a worker, is the right side of that trade.
    ///
    /// Prefers the UI `workflow` graph (what ComfyUI's Load accepts) over the API
    /// `prompt` graph, then the A1111 `parameters` block.
    pub fn copy_generation_data(&mut self) {
        let Some(item) = self.displayed_item else {
            self.show_toast("Nothing to copy");
            return;
        };
        self.ask_for_copy(item, DetailsCopy::GenerationData);
    }

    /// The raw generation data that was read for a copy.
    pub(super) fn copy_recipe(&mut self, item: usize, recipe: Option<String>) {
        if !self.is_generated(item) {
            return;
        }
        // A photo library's file is in RAM, or gone again. The others have been read on a worker.
        let held = self.source.remote().then(|| self.source.shared_bytes(item));
        let recipe = recipe.or_else(|| crate::media_details::recipe(&held?.ok()?));
        match recipe {
            Some(text) => self.effects.push(contract::CoreEffect::WriteClipboard(
                contract::ClipboardPayload::Text {
                    text,
                    toast: Some("Copied generation data".to_string()),
                },
            )),
            None => self.show_toast(UNREADABLE),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{clipboard_text_effects, test_core, wait_for_details};

    /// A PNG carrying one `tEXt` chunk, valid enough for the real extractor.
    pub(in crate::app_core_impl) fn png_with_text(keyword: &str, text: &str) -> Vec<u8> {
        fn crc32(kind: &[u8], data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in kind.iter().chain(data) {
                crc ^= b as u32;
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn push(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&crc32(kind, data).to_be_bytes());
        }
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        push(&mut png, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        let mut chunk = keyword.as_bytes().to_vec();
        chunk.push(0);
        chunk.extend_from_slice(text.as_bytes());
        push(&mut png, b"tEXt", &chunk);
        push(
            &mut png,
            b"IDAT",
            &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        push(&mut png, b"IEND", &[]);
        png
    }

    /// Seed a one-item deck backed by a real file on disk, so the copy commands
    /// exercise the actual read → extract → parse path.
    fn core_with_png(tag: &str, keyword: &str, text: &str) -> (AppCore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("blaze-gencopy-{}-{tag}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("img.png");
        std::fs::write(&path, png_with_text(keyword, text)).unwrap();
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![path.clone()]));
        core.playlist = blaze_core::Playlist::new(1, 0);
        core.displayed_item = Some(0);
        // The HUD toast is a rasterized pill, so its text is unreadable in a test.
        // The native path keeps the message as data — use it to assert on wording.
        core.native_toast = true;
        (core, path)
    }

    fn toast_text(core: &AppCore) -> Option<String> {
        core.toast_native.as_ref().map(|t| t.message.clone())
    }

    #[test]
    fn copy_generation_prompt_copies_only_the_positive_text() {
        let (mut core, path) = core_with_png(
            "prompt",
            "parameters",
            "a red bird on a wire\nNegative prompt: blurry\nSteps: 20, Seed: 7",
        );
        core.dispatch_action(Action::CopyGenerationPrompt);
        wait_for_details(&mut core);
        let got = clipboard_text_effects(&core);
        assert_eq!(got.len(), 1);
        // The positive prompt alone — not the negative, not the params. This is
        // the paste-into-a-generator payload.
        assert_eq!(got[0].0, "a red bird on a wire");
        assert_eq!(got[0].1.as_deref(), Some("Copied prompt"));
        let _ = std::fs::remove_file(&path);
    }

    /// An unresolvable prompt must refuse **with the reason**. A silent "nothing
    /// copied" reads as a broken command rather than as a fact about the file.
    #[test]
    fn copy_generation_prompt_refuses_an_unresolved_prompt_with_the_reason() {
        let graph = r#"{
          "1": {"class_type": "PromptCombinator", "inputs": {"input_list_1": "girl"}},
          "2": {"class_type": "CLIPTextEncode", "inputs": {"text": ["1", 0]}},
          "3": {"class_type": "EmptyLatentImage", "inputs": {"width": 64, "height": 64}},
          "4": {"class_type": "KSampler", "inputs": {"seed": 1, "steps": 10,
                "positive": ["2", 0], "negative": ["2", 0], "latent_image": ["3", 0]}},
          "5": {"class_type": "SaveImage", "inputs": {"images": ["4", 0]}}
        }"#;
        let (mut core, path) = core_with_png("unres", "prompt", graph);
        core.dispatch_action(Action::CopyGenerationPrompt);
        wait_for_details(&mut core);
        assert!(
            clipboard_text_effects(&core).is_empty(),
            "nothing may be copied when there is no prompt to copy"
        );
        let toast = toast_text(&core).expect("a toast explaining why");
        assert!(
            toast.contains("PromptCombinator"),
            "the refusal must name the cause: {toast}"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// The payload copies **byte-for-byte**. Re-serializing would reorder keys and
    /// change bytes, and the whole point of this command is that the result loads
    /// back into the tool that wrote it.
    #[test]
    fn copy_generation_data_is_verbatim() {
        let graph = "{\"1\":  {\"class_type\":\"SaveImage\",   \"inputs\": {} }}";
        let (mut core, path) = core_with_png("verbatim", "prompt", graph);
        core.dispatch_action(Action::CopyGenerationData);
        wait_for_details(&mut core);
        let got = clipboard_text_effects(&core);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, graph, "the payload must not be reformatted");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_generation_commands_say_so_on_an_ordinary_photo() {
        let (mut core, path) = core_with_png("plain", "Software", "some editor");
        for action in [Action::CopyGenerationPrompt, Action::CopyGenerationData] {
            core.toast_native = None;
            core.dispatch_action(action);
            wait_for_details(&mut core);
            assert!(clipboard_text_effects(&core).is_empty(), "{action:?}");
            assert_eq!(
                toast_text(&core).as_deref(),
                Some("No generation metadata"),
                "{action:?} must explain itself"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn copy_description_uses_the_cache_and_carries_a_toast() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        core.descriptions.insert(0, Ok("A calico cat.".to_string()));
        core.dispatch_action(Action::CopyDescription);
        let got = clipboard_text_effects(&core);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "A calico cat.");
        assert_eq!(got[0].1.as_deref(), Some("Copied description"));
    }
}
