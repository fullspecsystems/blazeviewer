//! **Metadata panels** — the `AppCore` half of [`crate::meta`] and [`crate::media_details`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! EXIF rows, the cached per-item panel data, the off-thread media-details probe, and the
//! animation detail rows.
//!
//! ⚠ Everything cached here is RAM-only and dies with the process — `meta_cache` is named in
//! the privacy guarantee's inventory. EXIF is read on demand from the file; nothing is
//! written back except through the explicit save-rotation command.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::media_details::{
    Answer, DetailsCopy, DetailsProbe, Looked, ProbeState, Probed, WaitingCopy,
};

/// How long an answer may take before anybody has to hear about it.
const SOON: Duration = Duration::from_millis(250);

/// How long a copy waits for a word on whether the file is still the one that's known.
const FOR_A_LOOK: Duration = Duration::from_secs(2);

/// After this long without a change, a file can be told apart from the next version ([`blaze_source::Revision::settled`]).
const WRITTEN: Duration = Duration::from_millis(2500);

const NOTHING_COPIED: &str = "Nothing copied. The file was still being read.";
const TOO_SLOW: &str = "Nothing copied. Reading the file takes too long.";
const KEEPS_CHANGING: &str = "Nothing copied. The file keeps changing.";
/// At the end of what's known of a file that couldn't be read.
pub(super) const UNREAD: &str = "Couldn't read the rest of this file";
pub(super) const TOO_LARGE: &str = "Only the beginning of this large file was read";

/// Why there may be more to say about a file than what's known of it.
pub(super) fn missing(details: &crate::app_core::ItemDetails) -> Option<&'static str> {
    match details.probe_state {
        ProbeState::Failed => Some(UNREAD),
        ProbeState::Ready if details.partial => Some(TOO_LARGE),
        _ => None,
    }
}

impl AppCore {
    /// Keep poster geometry intact for the renderer. While the background
    /// probe is pending (or if it fails), only the container is known.
    pub(super) fn readout_format(
        &self,
        meta: &crate::meta::PhotoMeta,
    ) -> (Option<(u32, u32)>, std::borrow::Cow<'static, str>) {
        // The library knows best: what a raw photo's decoder shows can be a JPEG that's inside.
        if let Some(codec) = self.library_format() {
            return (Some((meta.w, meta.h)), codec);
        }
        if self.displayed_item.is_some_and(|i| self.item_is_audio(i)) {
            // The size is the cover's, and the name's ending says less than the decoder.
            let format = self.track_facts().map(|f| f.format.clone().into());
            return (None, format.unwrap_or(meta.codec.into()));
        }
        if meta.codec != crate::engine::DISC_ARTWORK {
            return (Some((meta.w, meta.h)), meta.codec.into());
        }
        self.displayed_item
            .and_then(|item| self.exif_cache.get(&item)?.video_format)
            .map_or((None, "M2TS".into()), |(w, h, codec)| {
                (Some((w, h)), codec.into())
            })
    }

    /// Whether this is the format of a library's own picture, not of the photo's file.
    pub(super) fn stand_in(&self, codec: &str) -> bool {
        self.source.remote() && codec == blaze_decode::LIBRARY_PICTURE
    }

    /// One set of model fields for both Details and Copy Image Details.
    pub(super) fn model_fields(
        &self,
        item: usize,
        meta: &crate::meta::PhotoMeta,
        model: &blaze_decode::ModelInfo,
    ) -> Vec<(&'static str, String)> {
        let mut fields = Vec::new();
        if let Some(label) = &model.label {
            fields.push(("Dimensions", crate::meta::label_size(label, false)));
        } else if let Some(scene) = &model.scene {
            fields.push(("Dimensions", crate::scene_art::dimensions(scene)));
        } else if let Some(pict) = &model.pict {
            fields.push(("Dimensions", format!("{} × {}", pict.size.0, pict.size.1)));
        } else if let Some(g) = &model.geometry {
            fields.push(("Dimensions", meta.model_dimensions(g, false)));
            if let Some(v) = self
                .live_model
                .ready_for(item, self.content_gen)
                .and(self.live_model.volume)
            {
                let (scale, units) = match g.units.to_mm() {
                    Some(mm) => ((mm / 10.0).powi(3), "cm³"),
                    None if meta.codec == "STL" => (0.001, "cm³ (assumed mm)"),
                    None => (1.0, "units³"),
                };
                fields.push((
                    "Solid volume",
                    format!("≈ {} {units}", crate::meta::model_number(v * scale)),
                ));
            }
            fields.push(("Triangles", hud::format_thousands(g.triangles as u64)));
            fields.push(("Vertices", hud::format_thousands(g.vertices as u64)));
            fields.push(("Objects", hud::format_thousands(g.objects.into())));
            if g.skipped > 0 {
                fields.push(("Skipped triangles", hud::format_thousands(g.skipped)));
            }
        } else {
            fields.push(("Preview", "Embedded 3MF thumbnail".into()));
        }
        fields.push(("Format", meta.codec.into()));
        fields.push((
            "File Size",
            format!("{} bytes", hud::format_thousands(model.source_bytes)),
        ));
        // What of a PICT Blaze doesn't draw yet (task #457).
        if let Some(missing) = model.pict.as_ref().and_then(|p| p.not_drawn.as_ref()) {
            fields.push(("Not drawn", missing.clone()));
        }
        // What a piece of scene art says about itself, and how it's drawn (task #173).
        if let Some(scene) = &model.scene {
            fields.extend(crate::scene_art::fields(scene));
        }
        // What isn't as the program that made the label would have it.
        if let Some(label) = &model.label {
            if label.shows_today {
                fields.push(("Date", "Today's, set when printed".into()));
            }
            for (name, list) in [
                ("Not drawn", &label.not_drawn),
                ("Not exact", &label.approximate),
                ("Fonts", &label.fonts),
            ] {
                if !list.is_empty() {
                    fields.push((name, crate::meta::short_list(list)));
                }
            }
        }
        for label in [
            "Title",
            "Designer",
            "Author",
            "Application",
            "OpenSCAD preview",
            "Description",
        ] {
            if let Some((_, value)) = model
                .metadata
                .iter()
                .find(|(k, v)| k.eq_ignore_ascii_case(label) && !v.trim().is_empty())
            {
                fields.push((
                    label,
                    value.split_whitespace().collect::<Vec<_>>().join(" "),
                ));
            }
        }
        fields
    }

    /// What the decoder said about the song on screen, once it has.
    pub(super) fn track_facts(&self) -> Option<&blaze_decode::audio_input::AudioFacts> {
        let item = self.displayed_item?;
        self.exif_cache.get(&item)?.track.as_ref()?.facts.as_ref()
    }

    pub(super) fn track_rows(&self, item: usize) -> Vec<DetailRow> {
        let Some(details) = self.exif_cache.get(&item) else {
            return Vec::new();
        };
        if details.probe_state == crate::media_details::ProbeState::Loading {
            return vec![DetailRow::Span {
                text: self.reading_details(item).into(),
                bold: false,
            }];
        }
        let size = DetailRow::Pair {
            label: "File Size".to_string(),
            value: format!("{} bytes", hud::format_thousands(details.size)),
        };
        let rows = details.track.iter().flat_map(|t| &t.rows).cloned();
        std::iter::once(size).chain(rows).collect()
    }

    /// The full-EXIF "nerd" panel rows for the displayed photo: a filename/path
    /// header (spanning both columns), then a two-column table of dimensions,
    /// codec, exact byte size, and every EXIF tag. Read on-demand from RAM
    /// (privacy task #2: nothing cached to disk). Capped to fit the screen height.
    pub fn exif_rows(&self) -> Vec<DetailRow> {
        let Some(item) = self.displayed_item else {
            return Vec::new();
        };
        let name = match self.source.name(item) {
            "" => self.library_file_name(item).unwrap_or_default(),
            name => name,
        };
        let mut rows = Vec::new();
        // Identity header: filename (bold) over its folder (the filename is already
        // shown above, so the path row is the parent directory only).
        // A library's photo often has none.
        if !name.is_empty() {
            rows.push(DetailRow::Span {
                text: file_name_of(name),
                bold: true,
            });
        }
        // Location row. A real file shows its on-disk folder. An archive entry
        // shows the archive's path, with the in-archive folder appended (after a
        // `›`) when the entry lives in a subfolder — so a zip's photos report
        // *where the zip is* plus *where inside it they are*.
        // A PDF's pages from an archive are where that entry is.
        let (container, place) = match self.archive_pdf_entry() {
            Some((archive, entry)) => (Some(archive), entry),
            None => (self.source.container(), name),
        };
        let location = match (self.item_folder(item), container) {
            (Some(p), _) => Some(p)
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.display().to_string()),
            (None, Some(zip)) => {
                let inner = Path::new(place)
                    .parent()
                    .map(|d| d.to_string_lossy().replace('\\', "/"))
                    .filter(|s| !s.is_empty());
                Some(match inner {
                    Some(dir) => format!("{} › {}", zip.display(), dir),
                    None => zip.display().to_string(),
                })
            }
            (None, None) => Path::new(place)
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.to_string_lossy().replace('\\', "/")),
        };
        if let Some(location) = location {
            rows.push(DetailRow::Span {
                text: location,
                bold: false,
            });
        }
        // A decode FAILURE (task #127): the file couldn't be shown by any rung of the
        // ladder. `current` is None on a failed decode, so there are no dimensions/codec
        // to report — name the reason here so the details still tell the full story
        // (mirrors the placeholder shown on the canvas).
        let decode_error = self.current_decode_error();
        if !decode_error.is_empty() {
            // A file with nothing to show (task #171) gets a note, not an error. Its reason is
            // already a sentence ("This PDF needs a password."), the same one the card shows, so
            // it stands alone: a "nothing to show (…)" wrapper only made it harder to read.
            rows.push(if self.current_nothing_to_show() {
                DetailRow::Pair {
                    label: "Note".to_string(),
                    value: decode_error,
                }
            } else {
                DetailRow::Pair {
                    label: "Error".to_string(),
                    value: format!("can't display this image ({decode_error})"),
                }
            });
        }
        rows.extend(self.library_rows(item));
        // What a song shows is its cover. The cover's size and format aren't the song's.
        if self.item_is_audio(item) {
            rows.extend(self.track_rows(item));
            return rows;
        }
        if self.item_is_text(item) {
            rows.extend(self.text_rows(item));
            return rows;
        }
        if let Some(meta) = &self.current {
            if let Some(model) = &meta.model {
                rows.extend(self.model_fields(item, meta, model).into_iter().map(
                    |(label, value)| DetailRow::Pair {
                        label: label.into(),
                        value,
                    },
                ));
                return rows;
            }
            let (dimensions, codec) = self.readout_format(meta);
            if let Some(count) = meta.pages {
                rows.push(DetailRow::Pair {
                    label: if self.source.page(item).is_some() {
                        "Page"
                    } else {
                        "Pages"
                    }
                    .into(),
                    value: self.pdf_position(count, false),
                });
            } else if let Some((w, h)) = dimensions {
                rows.push(DetailRow::Pair {
                    label: "Dimensions".to_string(),
                    value: format!("{w} × {h}"),
                });
            }
            // A library's stand-in says nothing about the photo's own file.
            if !self.stand_in(&codec) {
                rows.push(DetailRow::Pair {
                    label: "Codec".to_string(),
                    value: codec.to_uppercase(),
                });
            }
            // Recovery notice (task #127): this file was malformed but the decode
            // ladder salvaged it. Surface it right under the codec so anyone digging
            // into the details learns the file is non-conforming — and why it may
            // look imperfect — rather than the damage being silent.
            if let Some(reason) = &meta.recovered {
                rows.push(DetailRow::Pair {
                    label: "Recovered".to_string(),
                    value: format!("damaged file ({reason})"),
                });
            }
        }
        // Animation facts (frame count, live current frame, rate, loop) — right under
        // the codec so an animated file reads as one block.
        rows.extend(self.animation_rows(item));
        // File size + EXIF from the memoized read (populated by `ensure_exif_cached`
        // before this is called; a cold miss simply omits them until the next rebuild).
        if let Some(details) = self.exif_cache.get(&item) {
            // A video's container probe runs on a worker (task #98). Until it lands the
            // panel says so, rather than showing a table that looks complete but isn't;
            // `poll_details_probe` re-signals the Inspector when the result arrives.
            if details.probe_state == crate::media_details::ProbeState::Loading {
                rows.push(DetailRow::Span {
                    text: self.reading_details(item).into(),
                    bold: false,
                });
                return rows;
            }
            if let Some(size) = details.file_size() {
                rows.push(DetailRow::Pair {
                    label: "File Size".to_string(),
                    value: format!("{} bytes", hud::format_thousands(size)),
                });
            }
            // The Generation block (task #137) sits directly under the basic
            // identity facts — dimensions, codec, file size — and above the EXIF
            // table: it is what the user opened the panel for on an AI image, but
            // it is not itself an identity fact, so it does not split that group.
            // Built on its own path from `genmeta`, deliberately NOT through the
            // EXIF row loop below — `is_exif_blob` would drop a prompt at 256
            // bytes and `truncate_exif_value` would cut it to 72 characters.
            if let Some(gen) = &details.gen {
                rows.extend(crate::genmeta::detail_rows(gen));
            }
            let pdf = blaze_decode::pdf::is_pdf(name);
            let mut document_heading = false;
            for (tag, val) in &details.fields {
                if pdf {
                    if !document_heading && tag != "Page size" {
                        rows.push(DetailRow::Section {
                            text: "Document".into(),
                            actions: Vec::new(),
                        });
                        document_heading = true;
                    }
                    rows.push(DetailRow::Pair {
                        label: tag.clone(),
                        value: val.clone(),
                    });
                    continue;
                }
                // Skip binary blobs that render as meaningless hex (Apple
                // MakerNote/Padding are kilobytes long); truncate anything else
                // that's overlong so one field can't blow out the panel width.
                if is_exif_blob(tag, val) {
                    continue;
                }
                rows.push(DetailRow::Pair {
                    label: tag.clone(),
                    value: truncate_exif_value(val),
                });
                if tag == "Dolby Vision" {
                    use crate::video_session::DoviOutput;
                    if let Some(output) = self
                        .video
                        .as_ref()
                        .and_then(|v| v.as_session())
                        .filter(|v| v.item == item)
                        .and_then(|v| v.dovi_output)
                    {
                        let value = match output {
                            DoviOutput::Base if details.dovi_incompatible => {
                                "Base layer only · incorrect colors"
                            }
                            DoviOutput::Base => "Base layer only",
                            DoviOutput::Mapped => "Dolby Vision mapping",
                            DoviOutput::Enhanced => "Dolby Vision mapping + enhancement layer",
                        };
                        rows.push(DetailRow::Pair {
                            label: "Playback".into(),
                            value: value.into(),
                        });
                    }
                }
            }
            // The video's audio + subtitle tracks (task #98), under the basic facts.
            // Completeness-driven, so a probe that failed reads as "details
            // unavailable", never as "No audio".
            if let Some(catalog) = &details.media {
                rows.extend(crate::tracks::track_rows(catalog, details.has_audio));
            }
            if let Some(why) = missing(details) {
                rows.push(DetailRow::Span {
                    text: why.into(),
                    bold: false,
                });
            }
        }
        // Cap to what fits the screen height (~1.5x the font size per line) — for the
        // fixed-height HUD table only. The native Inspector scrolls, so it shows every row.
        if !self.native_inspector {
            if let Some(fit) = self.fit {
                let line_h = ((15.0 * self.viewport.scale_factor).max(8.0) * 1.5).max(1.0);
                let max_rows = (((fit.max_height as f32) - 40.0) / line_h).max(1.0) as usize;
                if rows.len() > max_rows {
                    rows.truncate(max_rows.saturating_sub(1));
                    rows.push(DetailRow::Span {
                        text: "…".to_string(),
                        bold: false,
                    });
                }
            }
        }
        rows
    }

    pub(super) fn reading_details(&self, item: usize) -> &'static str {
        use crate::video::LibraryItemKind;
        let probe = self.details_probe.as_ref().filter(|p| p.item == item);
        if probe.is_some_and(|p| p.is_stuck(self.now)) {
            return "Still reading. The drive may be slow or disconnected.";
        }
        match crate::video::item_kind(self.source.as_ref(), item) {
            LibraryItemKind::Image if blaze_decode::pdf::is_pdf(self.source.name(item)) => {
                "Reading PDF details…"
            }
            LibraryItemKind::Image => "Reading photo details…",
            LibraryItemKind::Audio(_) => "Reading audio details…",
            LibraryItemKind::Archive(_) => "Reading archive details…",
            LibraryItemKind::Text(_) => "Reading file details…",
            LibraryItemKind::Video(_) | LibraryItemKind::PhotoLibrary => "Reading video details…",
        }
    }

    /// See to it that the per-item Details (file size + raw tag/value pairs) get known, if they aren't. Never waits for a
    /// file (task #312): what isn't there yet is `Loading` afterwards, and [`poll_details_probe`](Self::poll_details_probe)
    /// takes it in. RAM-only, read-only (privacy #2).
    pub fn ensure_exif_cached(&mut self, item: usize) {
        if let Some(known) = self.exif_cache.get(&item) {
            if !known.brief {
                return self.look_again(item);
            }
            if self.details_probe.as_ref().is_some_and(|p| p.item == item) {
                return;
            }
        }
        // The facts of a model, a label or a piece of scene art arrived with the still. Never
        // reread a mesh looking for EXIF.
        if self.item_is_model(item)
            || blaze_decode::is_label(self.source.name(item))
            || self.item_is_scene_art(item)
        {
            return;
        }
        // A video's encoded bytes never enter RAM here (only playback fetches them):
        // the panel's file size comes from a stat (or the archive directory's size
        // hint for an entry), and its facts (duration/codec/fps/audio) from a
        // reader-metadata probe on a worker.
        // Exhaustive on purpose: the `Image` arm reads the item's **entire** encoded
        // bytes. That is only a bounded cost for a photo, so every kind must state its own
        // answer here rather than inherit the read by falling past a video-shaped `if let`.
        use crate::video::LibraryItemKind;
        match crate::video::item_kind(self.source.as_ref(), item) {
            LibraryItemKind::Video(_) => self.start_details_probe(item),
            LibraryItemKind::Image if blaze_decode::pdf::is_pdf(self.source.name(item)) => {
                self.start_details_probe(item)
            }
            // Its size comes from the disk, which can be a dead share.
            LibraryItemKind::Archive(_) | LibraryItemKind::Text(_) => {
                self.start_details_probe(item)
            }
            // Its tags come from bounded reads (audio plan §5.3, §6), never the whole file.
            LibraryItemKind::Audio(_) => self.start_details_probe(item),
            // Its size would take reading all of it.
            LibraryItemKind::PhotoLibrary => {
                self.exif_cache.insert(
                    item,
                    crate::app_core::ItemDetails::ready(
                        0,
                        vec![("Format".to_string(), "Apple photo library".to_string())],
                    ),
                );
            }
            // A photo library's files are in RAM, or not here at all. Neither takes any time.
            LibraryItemKind::Image if self.source.remote() => {
                if let Ok(bytes) = self.source.shared_bytes(item) {
                    let size = bytes.len() as u64;
                    let details = crate::media_details::of_photo(size, &bytes);
                    self.exif_cache.insert(item, details);
                }
            }
            LibraryItemKind::Image => self.start_details_probe(item),
        }
    }

    /// Opening a PDF or video container can stall indefinitely on an OS reader.
    fn start_details_probe(&mut self, item: usize) {
        self.start_reading(item, None);
    }

    /// Have the file of `item` read, or only looked at if it's still the one that's `known`.
    fn start_reading(&mut self, item: usize, known: Option<blaze_source::Revision>) {
        // Replacing the receiver cancels delivery. Don't leave an orphaned
        // Loading entry blocking the next visit to that page.
        self.drop_details_probe();
        // Off to a worker: opening a container is an unbounded wait (damaged file,
        // network share, a codec the OS reader labours over), and the event loop must
        // never take it. Record `Loading` — which the panel shows honestly, and which
        // also stops a second worker being spawned for this item — and let `tick`
        // pick the result up.
        if !self.exif_cache.contains_key(&item) {
            self.exif_cache
                .insert(item, crate::app_core::ItemDetails::loading());
        }
        // Two generations, deliberately: the deck's (has index `item` been reassigned
        // under us?) and a fresh one for this catalog alone (which file's tracks are
        // these?). See `AppCore::catalog_seq` — handing the deck's to both is what let a
        // picked track resolve against the next film's catalog.
        self.catalog_seq += 1;
        self.details_probe = Some(crate::media_details::spawn(
            &self.details_desk,
            &self.source,
            item,
            known,
            (self.details_gen, self.catalog_seq),
            self.right_now(),
        ));
    }

    /// The core's clock stands still while the app sleeps, for hours perhaps, and only goes on with the next tick. Whoever
    /// measures from a key press can't go by it.
    pub(super) fn right_now(&self) -> Instant {
        self.now.max(Instant::now())
    }

    /// What's known of `item` can be from a while ago, and its file another one by now. That's looked at once each time
    /// it comes up, for as long as somebody wants to know.
    fn look_again(&mut self, item: usize) {
        let looked = self.details_desk.looked.as_ref();
        if self.displayed_item != Some(item)
            || looked.is_some_and(|l| l.item == item)
            || self.details_probe.as_ref().is_some_and(|p| p.item == item)
        {
            return;
        }
        if let Some(known) = self.version_known(item) {
            self.start_reading(item, Some(known));
        }
    }

    /// Which version of its file the details of `item` are about, if it can be another one by now. What plays has its
    /// file open, and goes on with that one, whatever happens at its path.
    fn version_known(&self, item: usize) -> Option<blaze_source::Revision> {
        let details = self.exif_cache.get(&item)?;
        let known = details
            .from
            .filter(|_| details.probe_state == ProbeState::Ready)?;
        (!self.has_its_file_open(item)).then_some(known.revision)
    }

    /// Whether `item` plays, or could go on at any moment. A recording that's only shown where it was left has no player.
    fn has_its_file_open(&self, item: usize) -> bool {
        let song = self.audio_play.as_ref().is_some_and(|a| !a.parked);
        (self.video.is_some() || song)
            && !crate::media_details::is_photo(self.source.as_ref(), item)
    }

    /// Copy this about `item`, once its file has been read, and looked at again: it may be another one than the one
    /// that's known.
    pub(super) fn ask_for_copy(&mut self, item: usize, what: DetailsCopy) {
        // It couldn't be read the last time, which is no reason not to try now.
        self.retry_details(item);
        let now = self.right_now();
        // A look that has begun already can have been too early, and what's stuck may need a second try.
        let probe = self.details_probe.as_ref().filter(|p| p.item == item);
        if probe.is_some_and(|p| p.looks || p.is_stuck(now)) {
            self.drop_details_probe();
        }
        self.details_desk.looked = None;
        self.details_desk.copy = Some(WaitingCopy {
            item,
            what,
            asked: now,
            heard: now,
            told: false,
            rounds: 0,
            recipe: None,
        });
        self.go_on_with_copy();
    }

    /// Whatever the copy that somebody waits for needs next. At the latest after [`DetailsProbe::PATIENCE`] without any
    /// news they hear that there won't be one.
    fn go_on_with_copy(&mut self) {
        /// A read and a look are two, and a file that's replaced meanwhile takes two more.
        const ROUNDS: u32 = 8;
        let Some(copy) = self.details_desk.copy.as_ref() else {
            return;
        };
        let (item, what, rounds) = (copy.item, copy.what, copy.rounds);
        let needs_recipe = what == DetailsCopy::GenerationData && copy.recipe.is_none();
        if self.displayed_item.or(self.target_item) != Some(item) {
            return self.end_copy(NOTHING_COPIED);
        }
        if self.details_probe.as_ref().is_some_and(|p| p.item == item) {
            return self.wait_for_copy();
        }
        if self.picture_is_coming(item) {
            return self.wait_for_copy();
        }
        let known = self
            .exif_cache
            .get(&item)
            .map(|d| (d.probe_state, d.gen.is_some()));
        if matches!(known, None | Some((ProbeState::Loading, _))) {
            self.exif_cache.remove(&item);
            self.ensure_exif_cached(item);
            if self.details_probe.is_some() {
                return;
            }
        } else if !self.source.remote() {
            let raw = needs_recipe && known == Some((ProbeState::Ready, true));
            let looked = self.details_desk.looked.as_ref();
            let sure = looked.is_some_and(|l| l.item == item && l.sure);
            let version = self.version_known(item);
            if raw || (version.is_some() && !sure) {
                if rounds == ROUNDS {
                    return self.end_copy(KEEPS_CHANGING);
                }
                if let Some(copy) = self.details_desk.copy.as_mut() {
                    copy.rounds += 1;
                }
                return self.start_reading(item, version.filter(|_| !raw));
            }
        }
        let Some(copy) = self.details_desk.copy.take() else {
            return;
        };
        let looked = self.details_desk.looked.as_ref();
        let gone = looked.is_some_and(|l| l.item == item && l.gone);
        match what {
            DetailsCopy::Details => self.copy_known_details(item, gone),
            DetailsCopy::Prompt => self.copy_known_prompt(item),
            DetailsCopy::GenerationData => self.copy_recipe(item, copy.recipe.flatten()),
        }
    }

    /// Nothing has come yet. Whoever waits hears what for, and that it's been too long.
    fn wait_for_copy(&mut self) {
        let Some(copy) = self.details_desk.copy.as_mut() else {
            return;
        };
        let (now, item) = (self.now, copy.item);
        let probe = self.details_probe.as_ref().filter(|p| p.item == item);
        copy.heard = probe.map_or(copy.heard, |p| p.heard().max(copy.heard));
        let waited = now.saturating_duration_since(copy.heard);
        if waited >= FOR_A_LOOK && probe.is_some_and(|p| p.only_looks()) {
            // What's known is about the photo on screen. That's better than nothing, with a word about it.
            self.drop_details_probe();
            let (sure, gone) = (true, true);
            self.details_desk.looked = Some(Looked { item, sure, gone });
            return self.go_on_with_copy();
        }
        if waited >= DetailsProbe::PATIENCE {
            return self.end_copy(TOO_SLOW);
        }
        if !copy.told && now.saturating_duration_since(copy.asked) >= SOON {
            copy.told = true;
            self.show_toast(self.reading_details(item));
        }
    }

    /// There won't be a copy.
    fn end_copy(&mut self, why: &str) {
        if self.details_desk.copy.take().is_some() {
            self.show_toast(why);
        }
    }

    /// Another deck comes up, or none, so nothing that's being read for this one matters.
    pub(super) fn leave_details(&mut self) {
        self.end_copy(NOTHING_COPIED);
        self.details_probe = None;
        self.exif_cache.clear();
        let desk = &mut self.details_desk;
        (desk.looked, desk.coming, desk.outdated) = (None, None, None);
        desk.later.clear();
    }

    /// Let go of what's being read.
    fn drop_details_probe(&mut self) {
        if let Some(old) = self.details_probe.take() {
            self.forget_loading(old.item);
        }
    }

    /// Nothing is being read for `item`, so nothing may say that it is.
    fn forget_loading(&mut self, item: usize) {
        let loading = |d: &crate::app_core::ItemDetails| d.probe_state == ProbeState::Loading;
        if self.exif_cache.get(&item).is_some_and(loading) {
            self.exif_cache.remove(&item);
        }
    }

    /// The file has changed, so what's known of it is no longer so, nor what's being read right now.
    pub(super) fn forget_details(&mut self, item: usize) {
        self.exif_cache.remove(&item);
        if self.details_probe.as_ref().is_some_and(|p| p.item == item) {
            self.drop_details_probe();
        }
    }

    /// If the file of `item` couldn't be read the last time, it's worth another try.
    fn retry_details(&mut self, item: usize) {
        let failed = |d: &crate::app_core::ItemDetails| d.probe_state == ProbeState::Failed;
        if self.exif_cache.get(&item).is_some_and(failed) {
            self.exif_cache.remove(&item);
        }
    }

    /// `item` has come up. Whatever is known of it is from before.
    pub(super) fn details_come_up(&mut self, item: usize) {
        self.retry_details(item);
        self.details_desk.looked = None;
    }

    /// Whoever decoded a photo has read all of its file, so what it says comes along (task #312). Mostly it's newer than
    /// what's known already.
    pub(super) fn take_facts(
        &mut self,
        item: usize,
        facts: Option<Arc<dyn std::any::Any + Send + Sync>>,
    ) {
        let Some(Ok(facts)) = facts.map(|f| f.downcast::<crate::app_core::ItemDetails>()) else {
            return;
        };
        let facts = Arc::try_unwrap(facts).unwrap_or_else(|f| f.as_ref().clone());
        let here = self.displayed_item == Some(item);
        let known = self.exif_cache.get(&item);
        let versions = known.and_then(|k| k.from).zip(facts.from);
        let another = versions.is_some_and(|(known, new)| new.revision.is_another(&known.revision));
        // The picture on screen is from one file and this from another, such as the full size that's only read once
        // somebody stays. Whichever is older, both have to come from the one that's there now.
        let mixed = another && here && self.current.is_some() && !self.picture_is_coming(item);
        if another && !here && self.ring.is_tracked(item) {
            // There's a picture of the older one, and what's known stays with it until somebody comes there.
            let now = self.right_now();
            self.details_desk.later.entry(item).or_insert(now);
            return;
        }
        if let Some((known, new)) = versions.filter(|_| mixed) {
            let older = new.read < known.read;
            if !older && !new.revision.settled() {
                // It's still being written, and would be taken in again and again. Once that's over, perhaps.
                let at = self.right_now() + WRITTEN;
                self.details_desk.later.entry(item).or_insert(at);
                return;
            }
            self.details_desk.outdated = Some(item);
            if older {
                return;
            }
        }
        let news = !known.is_some_and(|known| known.says_the_same(&facts));
        if another {
            self.forget_movie(item);
        }
        self.exif_cache.insert(item, facts);
        if here {
            let (sure, gone) = (false, false);
            self.details_desk.looked = Some(Looked { item, sure, gone });
        }
        // Nobody has to read it now, except for the raw text that only a copy needs.
        let copy = self.details_desk.copy.as_mut().filter(|c| c.item == item);
        let raw = copy.is_some_and(|copy| {
            if another {
                copy.recipe = None;
            }
            copy.what == DetailsCopy::GenerationData
        });
        if !raw && self.details_probe.as_ref().is_some_and(|p| p.item == item) {
            self.details_probe = None;
        }
        if here && news {
            self.emit_panels_changed();
            if self.slot_content() == Some(SlotContent::Details) {
                self.show_overlay();
            }
        }
        self.go_on_with_copy();
    }

    /// When to look for what's being read. An answer mostly comes at once. When it doesn't, a dead share may take minutes,
    /// and the app shouldn't run at full speed for that long.
    pub(super) fn details_wake(&self) -> Option<Instant> {
        let desk = &self.details_desk;
        let later = self.displayed_item.and_then(|i| desk.later.get(&i));
        let later = later.map(|&at| at.max(self.now));
        let Some(probe) = self.details_probe.as_ref() else {
            // Whatever they wait for comes in a tick, after this has been looked at.
            let waits = desk.copy.is_some() || desk.outdated.is_some();
            return waits.then(|| self.now + self.frame_interval).or(later);
        };
        let waited = self.now.saturating_duration_since(probe.asked);
        let next = match waited < SOON {
            true => self.frame_interval,
            false if probe.is_stuck(self.now) => Duration::from_secs(1),
            false => Duration::from_millis(100),
        };
        let next = self.now + next;
        Some(later.map_or(next, |at| at.min(next)))
    }

    /// Whether a new picture of `item` is on its way, because its file was replaced.
    fn picture_is_coming(&self, item: usize) -> bool {
        self.details_desk.coming == Some(item)
    }

    /// While a file is being read: a photo's is only read for as long as somebody wants to know, and a film's that went by
    /// until it's stuck. Whoever looks at the panel sees when it takes unusually long.
    fn wait_for_details(&mut self) {
        // The Transcript needs to know a film's tracks, so it wants to know as much as Details do.
        let up = |tool| self.tool_up(tool).is_some();
        let details = up(crate::tools::Tool::Details) || up(crate::tools::Tool::Transcript);
        let copy = self.details_desk.copy.as_ref().map(|c| c.item);
        let here = self.displayed_item.or(self.target_item);
        let now = self.now;
        let Some(probe) = self.details_probe.as_mut() else {
            return;
        };
        probe.listen(now);
        let its = Some(probe.item);
        let stuck = probe.is_stuck(now);
        let wanted = match probe.photo {
            true => here == its && (details || copy == its),
            false => here == its || !stuck,
        };
        if !wanted {
            return self.drop_details_probe();
        }
        if std::mem::replace(&mut probe.told, stuck) != stuck {
            self.emit_panels_changed();
            if details && here == its {
                self.show_overlay();
            }
        }
    }

    /// Pick up a finished Details probe (called each tick).
    ///
    /// Accepts the result only if the deck generation **and** the item's identity still
    /// match what was requested: a rebuild reassigns indices, so an older result names a
    /// different file and is dropped rather than cached against the wrong photo. A dead
    /// worker marks the entry `Failed` — otherwise its `Loading` placeholder would sit on
    /// "Reading…" forever, and never re-probe (the placeholder is also the spawn guard).
    pub fn poll_details_probe(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if self.details_desk.coming.is_some() && self.target_caught_up() {
            self.details_desk.coming = None;
        }
        if let Some(item) = self.displayed_item {
            let later = &mut self.details_desk.later;
            if later.get(&item).is_some_and(|&at| self.now >= at) {
                later.clear();
                self.details_desk.outdated = Some(item);
            }
        }
        let outdated = self.details_desk.outdated.take();
        if let Some(item) = outdated.filter(|_| self.displayed_item == outdated) {
            self.take_in_another_file(item);
        }
        match self.details_probe.as_ref().map(|p| p.rx.try_recv()) {
            None => {}
            Some(Err(TryRecvError::Empty)) => self.wait_for_details(),
            Some(answer) => {
                if let Some(probe) = self.details_probe.take() {
                    self.take_answer(&probe, answer.ok());
                }
            }
        }
        self.go_on_with_copy();
    }

    /// `None`: the worker has tripped over the file.
    fn take_answer(&mut self, probe: &DetailsProbe, answer: Option<Answer>) {
        let item = probe.item;
        // A deck rebuilt while probing has reassigned the indices, and another file can have come to this one.
        if probe.gen != self.details_gen || self.source.name(item) != probe.identity {
            return self.forget_loading(item);
        }
        // Somebody has gone on to the next photo just now. If this one's file is another one, its picture has to be taken in
        // anew, too, and that's for when it comes up again.
        if probe.photo && self.displayed_item.or(self.target_item) != Some(item) {
            return self.forget_loading(item);
        }
        let now = self.right_now();
        let copy = self.details_desk.copy.as_mut();
        if let Some(copy) = copy.filter(|c| c.item == item) {
            copy.heard = now;
        }
        let looked = |gone| {
            let sure = true;
            Some(Looked { item, sure, gone })
        };
        match answer {
            Some(Answer::Same) => {
                self.details_desk.looked = looked(false);
                return;
            }
            Some(Answer::Unreachable) => {
                self.details_desk.looked = looked(true);
                return;
            }
            Some(Answer::Read(found)) => self.take_what_was_read(item, *found, probe.looks),
            None => {
                self.details_desk.looked = looked(true);
                // Keep the entry (so we don't respawn in a loop) but say so.
                self.exif_cache.change(item, |d| {
                    d.brief = false;
                    if d.probe_state == ProbeState::Loading {
                        d.probe_state = ProbeState::Failed;
                    }
                });
            }
        }
        if self.displayed_item == Some(item)
            && self.info_line_shown
            && self
                .current
                .as_ref()
                .is_some_and(|m| m.codec == crate::engine::DISC_ARTWORK)
        {
            self.show_info_line();
        }
        // The open Inspector may be sitting on this item's "Reading…" row.
        self.emit_panels_changed();
        // The probe may have landed mid-playback for the very video it describes —
        // the DoVi warning's second chance (the first is at session start).
        self.maybe_warn_dovi(item);
        if self.slot_content() == Some(SlotContent::Details) && self.displayed_item == Some(item) {
            self.show_overlay();
        }
    }

    /// The file of `item` has been read, perhaps by a look that wasn't certain it's still the one that's known.
    fn take_what_was_read(&mut self, item: usize, found: Probed, looks: bool) {
        let Probed { details, recipe } = found;
        let copy = self.details_desk.copy.as_mut();
        if let Some(copy) = copy.filter(|c| c.item == item) {
            copy.recipe = Some(recipe);
        }
        let known = self.exif_cache.get(&item);
        let known = known.filter(|d| d.probe_state == ProbeState::Ready);
        let versions = known.and_then(|k| k.from).zip(details.from);
        let another = known.zip(versions).is_some_and(|(known, (before, now))| {
            let whole = !details.partial && !known.partial;
            let doubt = whole && !before.revision.holds(&now.revision);
            now.revision.is_another(&before.revision) || (doubt && !known.says_the_same(&details))
        });
        let gone = details.probe_state == ProbeState::Failed && known.is_some() && !another;
        // It says what it did. A share that's gone for a moment takes nothing away from that, and neither does a film that
        // has begun to play meanwhile: its tracks are known by the numbers that this reading of them has. What the Mac says
        // about a film in an archive comes without them.
        let has_tracks = known.is_some_and(|k| k.media.is_some());
        let more = details.media.is_some() && !has_tracks;
        let same = known.is_some() && !another && !more;
        if same || (has_tracks && self.has_its_file_open(item)) {
            let sure = looks || gone;
            self.details_desk.looked = Some(Looked { item, sure, gone });
            self.exif_cache.change(item, |d| d.brief = false);
            if same && !gone {
                self.exif_cache.change(item, |d| d.from = details.from);
            }
            return;
        }
        let (sure, gone) = (false, false);
        self.details_desk.looked = Some(Looked { item, sure, gone });
        self.exif_cache.insert(item, details);
        let photo = crate::media_details::is_photo(self.source.as_ref(), item);
        if another && photo && self.displayed_item == Some(item) && self.current.is_some() {
            self.take_in_another_file(item);
        }
    }

    /// Another program has put another photo where the one on screen was read from. What's known of that one goes, and
    /// the new one comes up as soon as the workers have decoded it. Until then the old picture stays.
    fn take_in_another_file(&mut self, item: usize) {
        self.meta_cache.remove(&item);
        self.failed.remove(&item);
        self.failed_reason.remove(&item);
        self.preview_resident.remove(&item);
        self.upgrade_done.remove(&item);
        self.recognized_text.remove(&item);
        self.descriptions.remove(&item);
        self.frame_capture.described.remove(&item);
        self.forget_movie(item);
        // What's still being read of the old one is about the old one.
        let text = self.text_scan.take_if(|s| s.item == item);
        let words = self.describe_scan.take_if(|s| s.item == item);
        if text.is_some_and(|s| s.copy_when_done) || words.is_some_and(|s| s.copy_when_done) {
            self.show_toast("Nothing copied. The file has changed.");
        }
        self.invalidate_content();
        self.stop_playback();
        self.target_item = self.playlist.current();
        self.details_desk.coming = Some(item);
        self.details_desk.later.clear();
        self.request_prefetch();
    }

    /// Another photo may have another movie beside it, or none.
    fn forget_movie(&mut self, item: usize) {
        self.live_motion_cache.forget(item);
        self.live_facts.remove(&item);
        self.live_facts_job.take_if(|(of, _)| *of == item);
    }

    /// The old synchronous body, kept only for tests that need a probed entry without a
    /// tick loop. Never call this from the event loop — that is what
    /// [`Self::poll_details_probe`] exists to prevent.
    #[cfg(test)]
    pub fn probe_details_blocking(&mut self, item: usize) {
        self.catalog_seq += 1;
        let d = crate::media_details::probe_job(self.source.as_ref(), item, self.catalog_seq);
        self.exif_cache.insert(item, d);
    }

    /// Animation facts for the detailed panel: empty for a still. Once the sequence is
    /// decoded (playing, or eagerly prepped) it reports the live current frame, the
    /// average frame rate, the duration, and the loop count; before that, just a hint
    /// that `P` will play it. The codec/format is already shown by the Codec row above.
    pub fn animation_rows(&self, item: usize) -> Vec<DetailRow> {
        // A Live Photo (its pairing is resolved into `live_motion_cache` when the panel
        // opens) or an animated container. Neither → nothing to add.
        let is_live = self.is_live_photo(item);
        let is_animated = self.shows_animation();
        // Frame/timing detail needs a decoded sequence — the live playback, or the one
        // eagerly prepped for this item.
        let detail: Option<(usize, usize, Duration, u32)> = if let Some(pb) = &self.playback {
            Some((
                pb.index(),
                pb.frame_count(),
                pb.total_duration(),
                pb.loop_count(),
            ))
        } else if let Some(p) = self.prepared.as_ref().filter(|p| p.item == item) {
            let count = p.anim.frames.len();
            let total: Duration = p.anim.frames.iter().map(|f| f.delay).sum();
            Some((0, count, total, p.anim.loop_count))
        } else {
            None
        };
        if !is_live && !is_animated && detail.is_none() {
            return Vec::new();
        }
        // Reserve every row up front — the labels are known from the header sniff /
        // pairing, so a Live Photo or animation always shows the same rows. Values are a
        // pending placeholder until the sequence is decoded (eager prep on dwell), then
        // fill in **in place**, so the panel never reflows when the numbers land a beat
        // later. Playback then updates the live "Frame X / N" value with no row churn.
        // Once the sequence has failed to decode it never arrives, so say so
        // rather than leave the placeholder up.
        let pending = if self.eager_prep_failed == Some(item) {
            "Unavailable"
        } else {
            "…"
        };
        // A Live Photo playing through the video session (task #216): no decoded frames to
        // count, so the companion's header facts stand in, before, during and after.
        if is_live && detail.is_none() {
            if let Some(facts) = self.live_facts.get(&item) {
                let at = self
                    .session_ref()
                    .filter(|v| v.item == item && v.clip.is_live_photo())
                    .and_then(|v| v.session.current_pts);
                let [live, frame, rate, duration] = facts.rows(at, pending);
                return [
                    ("Live Photo", live),
                    ("Frame", frame),
                    ("Frame Rate", rate),
                    ("Duration", duration),
                ]
                .into_iter()
                .map(|(label, value)| DetailRow::Pair {
                    label: label.to_string(),
                    value,
                })
                .collect();
            }
        }
        let mut rows = Vec::new();
        // A Live Photo names itself + its frame count (the Codec row shows the still's
        // format); an animation's count lives in the Frame row below.
        if is_live {
            rows.push(DetailRow::Pair {
                label: "Live Photo".to_string(),
                value: detail.map_or(pending.to_string(), |(_, count, _, _)| {
                    format!("{count} frames")
                }),
            });
        }
        rows.push(DetailRow::Pair {
            label: "Frame".to_string(),
            value: detail.map_or(pending.to_string(), |(idx, count, _, _)| {
                format!("{} / {}", idx + 1, count)
            }),
        });
        rows.push(DetailRow::Pair {
            label: "Frame Rate".to_string(),
            value: detail.map_or(pending.to_string(), |(_, count, total, _)| {
                let secs = total.as_secs_f64();
                if secs > 0.0 {
                    format!("{:.1} fps", count as f64 / secs)
                } else {
                    pending.to_string()
                }
            }),
        });
        rows.push(DetailRow::Pair {
            label: "Duration".to_string(),
            value: detail.map_or(pending.to_string(), |(_, _, total, _)| {
                format!("{:.2} s", total.as_secs_f64())
            }),
        });
        // A Live Photo always plays once; the loop count is only meaningful for a
        // GIF/APNG/WebP loop.
        if !is_live {
            rows.push(DetailRow::Pair {
                label: "Loop".to_string(),
                value: detail.map_or(pending.to_string(), |(_, _, _, loops)| {
                    if loops == 0 {
                        "Forever".to_string()
                    } else {
                        format!("{loops}×")
                    }
                }),
            });
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{
        five_photos, seed_details, test_core, track, wait_for_details,
    };
    use crate::overlay::InspectorTab;

    fn displayed_model(name: &str, data: &[u8]) -> AppCore {
        let mut core = test_core();
        let image = blaze_decode::decode_named_bytes(
            name,
            data,
            Some(blaze_decode::FitBox {
                max_width: 160,
                max_height: 90,
            }),
            false,
        )
        .unwrap();
        // No backing file. All details including file size must come from the decode.
        core.source = Arc::new(blaze_source::FsSource::new(vec![PathBuf::from(name)]));
        core.displayed_item = Some(0);
        core.current = Some(meta_for(core.source.as_ref(), 0, Path::new(""), &image));
        core.settings.info_show_resolution = true;
        core.ensure_exif_cached(0);
        core
    }

    /// A made-up PICT: a bitmap of 16 by 2.
    fn small_pict() -> Vec<u8> {
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0x11, 0x01]);
        file.extend([0x90, 0, 2]);
        for _ in 0..3 {
            file.extend([0, 0, 0, 0, 0, 2, 0, 16]);
        }
        file.extend([0, 0, 0xFF, 0x00, 0x00, 0xFF, 0xFF]);
        file
    }

    /// A PICT's Details say what it is and what of it isn't drawn, and nothing about a model, though the decoder's notes
    /// travel the same way.
    #[test]
    fn a_picts_details_say_what_isnt_drawn() {
        let mut core = displayed_model("old.pict", &small_pict());
        let text = core.details_panel().copy_text();
        for expected in ["Dimensions: 16 × 2", "Format: PICT"] {
            assert!(text.contains(expected), "{text}");
        }
        for wrong in [
            "Triangles",
            "Vertices",
            "Units",
            "Objects",
            "3MF",
            "Not drawn",
        ] {
            assert!(!text.contains(wrong), "{text}");
        }
        // The decoder says what it left out: here as if this computer had no font for a label.
        let meta = core.current.as_mut().unwrap();
        let old = meta.model.take().unwrap();
        meta.model = Some(Arc::new(blaze_decode::ModelInfo {
            source_bytes: old.source_bytes,
            geometry: None,
            metadata: Vec::new(),
            label: None,
            scene: None,
            pict: Some(blaze_decode::PictInfo {
                size: (16, 2),
                not_drawn: Some("1 text".into()),
            }),
        }));
        let text = core.details_panel().copy_text();
        assert!(text.contains("Not drawn: 1 text"), "{text}");
    }

    /// The line under a picture gives a PICT's size in pixels, as for any picture. It said "Embedded preview", which is what
    /// a 3MF without its model says.
    #[test]
    fn the_line_under_a_pict_gives_its_size() {
        let core = displayed_model("old.pict", &small_pict());
        let parts = core.info_line_parts(core.current.as_ref().unwrap());
        assert!(parts.contains(&"16×2".to_string()), "{parts:?}");
        assert!(!parts.iter().any(|p| p.contains("preview")), "{parts:?}");
    }

    /// And under a piece of scene art it gives the size of its screen in characters. It said "Embedded preview" as well.
    #[test]
    fn the_line_under_scene_art_gives_its_screen() {
        let core = displayed_model("a.ans", b"hello\r\nthere\r\n");
        let parts = core.info_line_parts(core.current.as_ref().unwrap());
        assert_eq!(parts, ["a.ans", "80×2 characters"]);
    }

    /// A label's size is the one on tape, and what's missing from the picture is said, in the panel and in the copy.
    #[test]
    fn a_labels_details_say_its_size_and_what_is_missing() {
        let mut core = displayed_model("tape.LBX", include_bytes!("../../testdata/parts.lbx"));
        let text = core.details_panel().copy_text();
        for expected in [
            "Dimensions: 35.3 × 17.6 mm",
            "Format: LBX",
            "Not drawn: NOSUCHCODE barcode, frame",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert!(
            !text.contains("Not exact") && !text.contains("Fonts"),
            "{text}"
        );
        assert!(!text.contains("Date:"), "{text}");
        assert!(!text.contains("secret"), "{text}");
        assert!(core.info_line_main().unwrap().contains("35.3×17.6 mm"));
        core.copy_image_details();
        let copied = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text.clone()),
            _ => None,
        });
        let copied = copied.expect("copied at once");
        assert!(
            copied.contains("Not drawn: NOSUCHCODE barcode, frame"),
            "{copied}"
        );
        assert_eq!(copied.matches("File Size").count(), 1, "{copied}");
    }

    /// A piece of scene art says who made it in the record at its end, and Details shows that
    /// with its size in characters, in the panel and in the copy. None of it is read a second
    /// time: it came with the picture.
    #[test]
    fn scene_art_details_come_with_the_picture() {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = b"\x1b[1;5;33;44mHi\x1a".to_vec();
        let mut record = sauce::record(sauce::CHARACTER, 1, [80, 1], 0b01100, "IBM VGA");
        record[7..16].copy_from_slice(b"Two Words");
        record[42..50].copy_from_slice(b"Somebody");
        record[62..69].copy_from_slice(b"A Group");
        record[82..90].copy_from_slice(b"19960901");
        file.extend(record);
        let mut core = displayed_model("hello.ANS", &file);
        assert!(core.item_is_scene_art(0));
        assert!(core.exif_cache.is_empty(), "nothing was read for it");
        let text = core.details_panel().copy_text();
        for expected in [
            "Dimensions: 80 × 1 characters, 720 × 22 px",
            "Format: ANSI",
            "Title: Two Words",
            "Artist: Somebody",
            "Group: A Group",
            "Date: 1996-09-01",
            "Font: IBM VGA",
            "Cells: 9 px wide, DOS screen",
            "Colors: Some text blinks",
        ] {
            assert!(text.contains(expected), "{expected} is missing in:\n{text}");
        }
        assert!(!text.contains("3MF"), "{text}");
        core.copy_image_details();
        let copied = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text.clone()),
            _ => None,
        });
        let copied = copied.expect("copied at once");
        assert!(copied.contains("Artist: Somebody"), "{copied}");
        assert_eq!(copied.matches("File Size").count(), 1, "{copied}");
    }

    #[test]
    fn details_say_when_a_label_shows_todays_date() {
        let mut core = displayed_model("tape.lbx", include_bytes!("../../testdata/parts.lbx"));
        let meta = core.current.as_mut().unwrap();
        let old = meta.model.take().unwrap();
        meta.model = Some(Arc::new(blaze_decode::ModelInfo {
            source_bytes: old.source_bytes,
            geometry: None,
            metadata: Vec::new(),
            label: Some(blaze_decode::LabelInfo {
                shows_today: true,
                ..old.label.clone().unwrap()
            }),
            scene: None,
            pict: None,
        }));
        let text = core.details_panel().copy_text();
        assert!(text.contains("Date: Today's, set when printed"), "{text}");
    }

    #[test]
    fn a_long_list_in_details_is_cut_short() {
        let names = |n: usize| (1..=n).map(|i| format!("F{i}")).collect::<Vec<_>>();
        assert_eq!(crate::meta::short_list(&names(2)), "F1, F2");
        assert_eq!(crate::meta::short_list(&names(6)), "F1, F2, F3, F4, F5, F6");
        assert_eq!(
            crate::meta::short_list(&names(9000)),
            "F1, F2, F3, F4, F5, F6 and 8,994 more"
        );
    }

    #[test]
    fn model_details_use_mesh_axes_and_report_assumed_units_and_bad_faces() {
        let data = b"solid part\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 12.5 0 0\nvertex 0 3 7\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 80 0 0\nvertex NaN 0 0\nvertex 0 0 0\nendloop\nendfacet\nendsolid part\n";
        let mut core = displayed_model("part.STL", data);
        let text = core.details_panel().copy_text();
        for expected in [
            "Dimensions: 12.5 × 3 × 7 mm (assumed)",
            "Triangles: 1",
            "Vertices: 6",
            "Objects: 1",
            "Skipped triangles: 1",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert!(text.contains(&format!("File Size: {} bytes", data.len())));
        assert!(core
            .info_line_main()
            .unwrap()
            .contains("12.5×3×7 mm (assumed)"));
        core.copy_image_details();
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text {text, ..}
        ) if text.contains("12.5 × 3 × 7 mm (assumed)") && text.contains("Skipped triangles: 1"))));
    }

    #[test]
    fn model_details_obj_does_not_invent_a_print_scale() {
        let core = displayed_model("scene.obj", b"v 0 0 0\nv 2 0 0\nv 0 0.125 0\nf 1 2 3\n");
        let text = core.details_panel().copy_text();
        // The OBJ loader converts Y-up into the viewer’s Z-up coordinates.
        assert!(text.contains("2 × 0 × 0.125 units"), "{text}");
        assert!(!text.contains(" mm"));
    }

    #[test]
    fn model_details_3mf_scale_and_designer_come_from_the_build() {
        use std::io::{Cursor, Write};
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(br#"<model unit="inch"><metadata name="Title">Bracket</metadata>
          <metadata name="Designer">A &amp; B</metadata><metadata name="Application">Slicer</metadata>
          <resources><object id="1"><mesh><vertices>
          <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources>
          <build><item objectid="1"/><item objectid="1" transform="1 0 0 0 1 0 0 0 1 2 0 0"/></build></model>"#).unwrap();
        let data = z.finish().unwrap().into_inner();
        let core = displayed_model("part.3mf", &data);
        let text = core.details_panel().copy_text();
        for expected in [
            "76.2 × 25.4 × 0 mm",
            "Objects: 2",
            "Triangles: 2",
            "Designer: A & B",
            "Title: Bracket",
            "Application: Slicer",
        ] {
            assert!(text.contains(expected), "{text}");
        }
    }

    /// **Regression — the silent one.** A `TrackId`'s whole contract is that `local_id` means
    /// something only within the generation it carries. The probe was handed the **deck**
    /// generation, which every film in a folder shares, so an id minted on one film compared
    /// equal against the next film's catalog and matched whatever stream sat at that
    /// `local_id`: a subtitle track picked as Arabic came back as **Korean** on the next
    /// episode — ticked, no error, no way to tell. `resolve_track`'s stale guard could never
    /// fire, because the two generations were the same number.
    ///
    /// Each catalog must mint its own generation, and the deck's must stay a separate count.
    /// (Verified to fail without the fix: both sides read 0.)
    #[test]
    fn each_probe_mints_its_own_catalog_generation() {
        let mut core = test_core();
        core.source = five_photos();

        core.probe_details_blocking(0);
        let first = core.catalog_seq;
        core.probe_details_blocking(1);
        let second = core.catalog_seq;

        assert_ne!(
            first, second,
            "two files in one deck must not share a catalog generation — that is the bug"
        );
        assert!(second > first, "and it advances rather than cycling");
        // The deck did not change, so its own generation must not have moved: conflating
        // these two counts is exactly what caused the defect.
        assert_eq!(
            core.details_gen, 0,
            "the deck generation is a separate question"
        );
    }

    fn seeded_rows(core: &AppCore, item: usize) -> Vec<String> {
        let d = core.exif_cache.get(&item).expect("seeded");
        let mut rows = Vec::new();
        if let Some(cat) = &d.media {
            rows = crate::tracks::track_rows(cat, d.has_audio);
        }
        rows.iter()
            .map(|r| match r {
                DetailRow::Span { text, .. } | DetailRow::Section { text, .. } => {
                    format!("[{text}]")
                }
                other => other.line(),
            })
            .collect()
    }

    /// A described catalog reaches the Details table as real per-track rows — the
    /// user-visible point of task #98 (this is what retires the `Audio: Yes` placeholder).
    #[test]
    fn a_described_catalog_becomes_per_track_details_rows() {
        let mut core = test_core();
        let cat = blaze_decode::MediaTrackCatalog::new(
            1,
            blaze_decode::MediaBackend::FFmpeg,
            blaze_decode::TrackSet::complete(vec![track("AAC", "eng")]),
            blaze_decode::TrackSet::complete(vec![]),
        );
        seed_details(&mut core, 0, Some(cat), Some(true));
        assert_eq!(
            seeded_rows(&core, 0),
            vec![
                "[Audio]",
                "Track 1: English · AAC stereo · 48 kHz",
                "Subtitles: No",
            ]
        );
    }

    /// The rule that matters most in the panel: a probe that could not enumerate a file
    /// which *does* have audio must never render as "No audio".
    #[test]
    fn an_unenumerable_catalog_never_renders_as_no_audio() {
        let mut core = test_core();
        let cat = blaze_decode::MediaTrackCatalog::unavailable(
            1,
            blaze_decode::MediaBackend::MediaFoundation,
        );
        seed_details(&mut core, 0, Some(cat), Some(true));
        let rows = seeded_rows(&core, 0);
        assert_eq!(rows, vec!["Audio: Present — details unavailable"]);
        assert!(!rows.iter().any(|r| r == "Audio: No"));
    }

    /// A still (no catalog) adds no track rows at all.
    #[test]
    fn a_still_adds_no_track_rows() {
        let mut core = test_core();
        seed_details(&mut core, 0, None, None);
        assert!(seeded_rows(&core, 0).is_empty());
    }

    /// Land a probe result as the worker would, so the staleness rules can be driven
    /// without a real container.
    fn fake_probe(core: &mut AppCore, gen: u64, item: usize, identity: &str) {
        let (tx, rx) = std::sync::mpsc::channel();
        let details = crate::app_core::ItemDetails {
            size: 99,
            fields: vec![("Video codec".into(), "HEVC".into())],
            media: None,
            video_format: Some((1920, 1080, "HEVC")),
            has_audio: Some(true),
            probe_state: crate::media_details::ProbeState::Ready,
            dovi_incompatible: false,
            dovi: None,
            gen: None,
            track: None,
            ..Default::default()
        };
        tx.send(details.into()).unwrap();
        core.exif_cache
            .insert(item, crate::app_core::ItemDetails::loading());
        core.details_probe = Some(crate::media_details::DetailsProbe::answering(
            gen,
            item,
            identity.to_string(),
            rx,
        ));
    }

    #[test]
    fn disc_artwork_never_supplies_the_movie_format() {
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![PathBuf::from(
            "film.m2ts",
        )]));
        core.displayed_item = Some(0);
        core.settings.info_show_resolution = true;
        core.settings.info_show_codec = true;
        let mut image = crate::engine::video_placeholder(crate::video::VideoContainer::Avchd);
        image.codec = crate::engine::DISC_ARTWORK;
        core.current = Some(meta_for(core.source.as_ref(), 0, Path::new(""), &image));
        assert!(!core.info_line_content().unwrap().contains("320×180"));
        assert_eq!(core.info_line_codec(), "M2TS");
        let name = core.source.name(0).to_owned();
        fake_probe(&mut core, 3, 0, &name);
        core.details_gen = 3;
        core.poll_details_probe();
        assert!(core.info_line_main().unwrap().contains("1920×1080"));
        assert_eq!(core.info_line_codec(), "HEVC");
        let details = core.details_panel().copy_text();
        assert!(details.contains("Dimensions: 1920 × 1080"));
        assert!(!details.contains("320 × 180"));
        assert_eq!(core.current.as_ref().unwrap().w, 320);
    }

    /// Its tags and what it sounds like, and nothing about the size and format of its cover.
    #[test]
    fn details_of_a_song() {
        let _on = crate::audio::force(true);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("song.wav");
        // Two seconds of 16-bit mono at 8 kHz, named "Hello".
        let format = b"fmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0";
        let title = b"LIST\x12\0\0\0INFOINAM\x06\0\0\0Hello\0";
        let sound = [&b"data\x00\x7D\0\0"[..], &[0; 32_000]].concat();
        let all = [&b"WAVE"[..], format, title, &sound].concat();
        let size = (all.len() as u32).to_le_bytes();
        std::fs::write(&path, [&b"RIFF"[..], &size, &all].concat()).unwrap();
        // Not just now, or it would be read again for the copy, on a thread where this test hasn't turned audio on.
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let then = std::time::SystemTime::now() - Duration::from_secs(60);
        file.set_modified(then).unwrap();
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![path.clone()]));
        (core.displayed_item, core.target_item) = (Some(0), Some(0));
        core.settings.info_show_filename = true;
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let picture =
            crate::engine::decode_item_cancellable(core.source.as_ref(), 0, None, false, &cancel);
        core.current = Some(meta_for(
            core.source.as_ref(),
            0,
            folder.path(),
            &picture.unwrap(),
        ));
        core.ensure_exif_cached(0);
        let text = |core: &AppCore| core.details_panel().copy_text();
        assert!(text(&core).contains("Reading audio details"));
        assert_eq!(core.info_line_main().as_deref(), Some("song.wav"));
        assert_eq!(core.info_line_codec(), "WAV");
        let probed = crate::media_details::probe_job(core.source.as_ref(), 0, 1);
        core.exif_cache.insert(0, probed);
        let ffmpeg = cfg!(feature = "ffprobe");
        let sound = match ffmpeg {
            true => {
                "\nSample Rate: 8 kHz, 16-bit\nChannels: Mono\nBitrate: 128 kbps\nDuration: 0:02"
            }
            false => "",
        };
        let rows = format!(
            "File Size: 32,070 bytes\nTrack\nTitle: Hello\nAudio\nFormat: WAV{sound}\nTags\nFormat: RIFF INFO"
        );
        assert_eq!(text(&core).splitn(3, '\n').last(), Some(&rows[..]));
        let line = if ffmpeg {
            "song.wav · 0:02"
        } else {
            "song.wav"
        };
        assert_eq!(core.info_line_main().as_deref(), Some(line));
        assert_eq!(core.info_line_codec(), "WAV");
        core.copy_image_details();
        crate::app_core_impl::test_support::wait_for_details(&mut core);
        let copied = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text),
            _ => None,
        });
        assert_eq!(copied, Some(&format!("song.wav\n{rows}")));
    }

    #[test]
    fn a_landed_probe_replaces_the_loading_entry_and_refreshes_the_panel() {
        let mut core = test_core();
        core.source = five_photos();
        core.details_gen = 3;
        let name = core.source.name(1).to_string();
        fake_probe(&mut core, 3, 1, &name);

        core.effects.clear();
        core.poll_details_probe();
        let d = core.exif_cache.get(&1).expect("cached");
        assert_eq!(d.probe_state, crate::media_details::ProbeState::Ready);
        assert_eq!(d.size, 99);
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)));
        assert!(core.details_probe.is_none());
    }

    /// The headline staleness rule: a probe that lands after a deck rebuild describes a
    /// *different file* at that index, so it must be dropped, not cached.
    #[test]
    fn a_probe_landing_after_a_deck_rebuild_is_rejected() {
        let mut core = test_core();
        core.source = five_photos();
        let name = core.source.name(1).to_string();
        fake_probe(&mut core, 3, 1, &name);
        core.details_gen = 4; // the deck was rebuilt while the worker ran

        core.poll_details_probe();
        assert_eq!(
            core.exif_cache.get(&1).map(|d| d.probe_state),
            None,
            "the stale result must not get in, and nothing is being read any more"
        );
        assert!(core.details_probe.is_none());
    }

    /// The subtler one the generation alone can't catch: same deck generation, but index
    /// `item` now names a different file.
    #[test]
    fn a_probe_whose_item_now_names_a_different_file_is_rejected() {
        let mut core = test_core();
        core.source = five_photos();
        fake_probe(&mut core, 0, 1, "some-other-file.mp4");

        core.poll_details_probe();
        assert_eq!(
            core.exif_cache.get(&1).map(|d| d.probe_state),
            None,
            "identity mismatch must reject the result, and it can be read anew"
        );
    }

    /// A minimal but genuinely valid PNG carrying one `tEXt` chunk — enough for
    /// `read_png_text` to walk, without committing a real generated image (whose
    /// payload is the user's, not a fixture; see the plan's *Fixtures* note).
    fn png_with_text(keyword: &str, text: &str) -> Vec<u8> {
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

    /// Someone wonders where the workflow of an AI image went. Affinity left it out when the image was exported, and the
    /// file says that it was Affinity (task #358).
    #[test]
    fn details_say_which_program_saved_a_picture_last() {
        let history = "<xmpMM:History><rdf:Seq><rdf:li stEvt:action=\"produced\" \
             stEvt:softwareAgent=\"Affinity Photo 2 2.6.5\"/></rdf:Seq></xmpMM:History>";
        let rows = |keyword, text| {
            let png = png_with_text(keyword, text);
            let mut core = test_core();
            core.source = five_photos();
            core.playlist = Playlist::new(1, 0);
            core.displayed_item = Some(0);
            let found = crate::media_details::of_photo(png.len() as u64, &png);
            core.exif_cache.insert(0, found);
            let rows = core.exif_rows().into_iter();
            rows.filter_map(|r| match r {
                DetailRow::Pair { label, value } => Some(format!("{label}: {value}")),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let of = |rows: Vec<String>| rows.last().cloned().unwrap();
        assert_eq!(
            of(rows("XML:com.adobe.xmp", history)),
            "Last saved with: Affinity Photo 2 2.6.5"
        );
        assert_eq!(of(rows("Software", "some editor")), "Software: some editor");
        assert!(of(rows("Comment", "some editor")).starts_with("File Size"));
    }

    /// End to end (task #137): a generated PNG on disk reaches the Details table
    /// as a Generation block, ahead of Dimensions, with the prompt as a labelled
    /// `Pair` — a prompt we *have* is a Pair (its text wraps in the value), while one
    /// we do not is an italic `Note`. It was a bare `Body` until a73d6561, which
    /// updated `genmeta/tests.rs` and missed this one.
    #[test]
    fn a_generated_png_lands_a_generation_block_in_the_details_table() {
        let dir = std::env::temp_dir().join(format!("blaze-genmeta-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("generated.png");
        let params = "a red bird on a wire\nNegative prompt: blurry\nSteps: 20, Seed: 4242";
        std::fs::write(&path, png_with_text("parameters", params)).unwrap();

        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![path.clone()]));
        core.playlist = Playlist::new(1, 0);
        core.displayed_item = Some(0);
        core.panels.inspector = Some(InspectorTab::Details);
        core.ensure_exif_cached(0);
        wait_for_details(&mut core);

        let gen = core.exif_cache[&0].gen.as_ref().expect("parsed");
        assert_eq!(gen.tool, crate::genmeta::GenTool::Automatic1111);

        let rows = core.exif_rows();
        let flat: Vec<String> = rows.iter().map(DetailRow::line).collect();
        let heading = flat
            .iter()
            .position(|r| r.contains("Generation"))
            .expect("a Generation heading");
        assert!(
            rows.iter().any(|r| matches!(
                r,
                DetailRow::Pair { label, value }
                    if label == "Prompt" && value == "a red bird on a wire"
            )),
            "the prompt must be a labelled Pair row: {flat:?}"
        );
        assert!(flat.iter().any(|r| r == "Seed: 4242"), "{flat:?}");
        // Under the basic identity facts — dimensions, codec, file size — which
        // stay together as one group, and above the EXIF table (owner, 2026-08-04).
        let size_at = flat
            .iter()
            .position(|r| r.starts_with("File Size"))
            .expect("a File Size row");
        assert!(
            size_at < heading,
            "the identity facts must not be split by the Generation block: {flat:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// The regression that matters for everyone else: an ordinary photo must grow
    /// no new rows at all, and pay for no parsing it cannot use.
    #[test]
    fn an_ordinary_photo_grows_no_generation_rows() {
        let dir = std::env::temp_dir().join(format!("blaze-genmeta-plain-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("plain.png");
        std::fs::write(&path, png_with_text("Software", "some editor")).unwrap();

        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![path.clone()]));
        core.playlist = Playlist::new(1, 0);
        core.displayed_item = Some(0);
        core.panels.inspector = Some(InspectorTab::Details);
        core.ensure_exif_cached(0);
        wait_for_details(&mut core);

        assert!(core.exif_cache[&0].gen.is_none(), "no recipe, no metadata");
        let rows = core.exif_rows();
        assert!(
            !format!("{rows:?}").contains("Generation"),
            "an ordinary photo must not sprout a Generation block: {rows:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// A dead worker must not leave the entry stuck on "Reading…" forever — the
    /// placeholder is also the spawn guard, so a stuck `Loading` would never re-probe.
    #[test]
    fn a_dead_worker_marks_the_entry_failed_rather_than_hanging_on_loading() {
        let mut core = test_core();
        core.source = five_photos();
        let name = core.source.name(1).to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        drop(tx); // the worker died without sending
        core.exif_cache
            .insert(1, crate::app_core::ItemDetails::loading());
        core.details_probe = Some(crate::media_details::DetailsProbe::answering(
            core.details_gen,
            1,
            name,
            rx,
        ));

        core.poll_details_probe();
        assert_eq!(
            core.exif_cache.get(&1).map(|d| d.probe_state),
            Some(crate::media_details::ProbeState::Failed)
        );
        assert!(core.details_probe.is_none());
    }

    /// The real thing, end to end: a real container, the real worker, the real poll.
    /// `ensure_exif_cached` must return **without** the catalog (it did not block), and
    /// the catalog must arrive on a later tick.
    #[cfg(any(windows, target_os = "macos", all(unix, feature = "ffvideo")))]
    #[test]
    fn a_real_video_probes_off_thread_and_lands_its_catalog() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/multitrack.mp4");
        assert!(fixture.exists(), "fixture missing: {}", fixture.display());

        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![fixture]));
        core.playlist = Playlist::new(1, 0);
        core.displayed_item = Some(0);

        core.ensure_exif_cached(0);
        // The event loop was not made to wait for the container open.
        assert_eq!(
            core.exif_cache.get(&0).map(|d| d.probe_state),
            Some(crate::media_details::ProbeState::Loading),
            "ensure_exif_cached must not block on the probe"
        );
        assert!(core.details_probe.is_some());
        assert!(
            core.details_wake().is_some(),
            "the probe must keep the loop ticking"
        );

        // Spin the poll as `tick` would, with a generous bound so a slow machine can't
        // flake but a genuine hang still fails.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while core.details_probe.is_some() && std::time::Instant::now() < deadline {
            core.poll_details_probe();
            std::thread::sleep(Duration::from_millis(5));
        }
        let d = core.exif_cache.get(&0).expect("cached");
        assert_eq!(
            d.probe_state,
            crate::media_details::ProbeState::Ready,
            "probe never landed"
        );
        let cat = d.media.as_ref().expect("catalog landed");
        assert_eq!(cat.audio.tracks.len(), 2, "the fixture's two audio tracks");
        assert_eq!(d.has_audio, Some(true));
        assert!(d
            .fields
            .iter()
            .any(|(k, v)| k == "Video codec" && v == "H.264"));
        // ...and it renders as real rows.
        let rows = crate::tracks::track_rows(cat, d.has_audio);
        assert!(matches!(&rows[0], DetailRow::Span { text, bold: true } if text == "Audio"));
    }
}
