//! The tools beside the picture, for the Mac (task #351): what each of them shows, as rows that Swift can read.
//!
//! The Inspector's one tab has one buffer of rows, one table of row actions and one list of chapters, and a
//! refresh replaces all three. With two tools on screen each needs its own, or refreshing the transcript would
//! take away the chapters that somebody is about to click. What the tools are and when they change is the
//! core's (`blaze_app_core::tools`). This is only how their content is laid out in rows.
//!
//! See `.taskmaster/docs/panel-architecture-plan.md`.

use blaze_app_core::panels::{
    DescribeBody, DetailRow, InspectorSnapshot, TextBody, TranscriptState,
};
use blaze_app_core::tools::{Shown, Tool};

use crate::{AppCoreHandle, ListedChapters};

/// A row for Swift: its kind and its one or two texts. The kinds are listed at `inspector_row_kind`.
type Row = (u8, String, String);

/// Copy on the caption's heading in the Text tab.
pub(crate) const COPY_CAPTION: &str = "copy_caption";

/// What one tool shows, laid out in rows, and what its rows can do.
#[derive(Default)]
pub(crate) struct ToolRows {
    /// The core's version of the tool that these rows are of. `None`: the tool is off screen and has none.
    version: Option<u64>,
    pub(crate) rows: Vec<Row>,
    /// The buttons on a heading (task #137): its row, the label and the action's id.
    pub(crate) actions: Vec<(usize, String, String)>,
    /// The chapters among the rows, and whose they are (task #341).
    pub(crate) chapters: ListedChapters,
}

impl ToolRows {
    /// Lay a tool's content out in rows. `about` is the item that its chapters belong to.
    pub(crate) fn of(content: &InspectorSnapshot, about: Option<(u64, usize)>) -> ToolRows {
        let mut rows: Vec<Row> = Vec::new();
        let mut actions = Vec::new();
        let mut chapters = ListedChapters {
            of: about,
            rows: Vec::new(),
        };
        let line = |kind: u8, text: &str| (kind, text.to_string(), String::new());
        // 9 = a button with its key beside it.
        let button = |row: usize, offer: &blaze_app_core::panels::Offer| {
            let (label, id) = (offer.label.to_string(), offer.action.id().to_string());
            (row, label, id)
        };
        match content {
            // It has a view of its own.
            InspectorSnapshot::Transcript(_) => {}
            // Text / Describe don't repeat a title row — the tab bar already labels them;
            // Details leads with the filename (its first Span).
            InspectorSnapshot::Text(panel) => {
                if let Some(caption) = &panel.caption {
                    actions.push((rows.len(), "Copy".to_string(), COPY_CAPTION.to_string()));
                    rows.push(line(0, &caption.name));
                    rows.push(line(2, &caption.text));
                    if caption.more {
                        rows.push(line(3, "The file goes on after this."));
                    }
                    rows.push(line(0, "In the picture"));
                }
                match &panel.body {
                    TextBody::NoPhoto => {}
                    TextBody::Scanning => rows.push(line(3, "Reading text…")),
                    TextBody::Idle(offer) => {
                        actions.push(button(rows.len(), offer));
                        rows.push((9, offer.label.into(), offer.key.clone()));
                    }
                    TextBody::Ready {
                        qr,
                        paragraphs,
                        ocr_error,
                    } => {
                        for q in qr {
                            rows.push((2, format!("QR code → {q}"), String::new()));
                        }
                        for p in paragraphs {
                            rows.push(line(2, p));
                        }
                        if paragraphs.is_empty() {
                            if let Some(e) = ocr_error {
                                rows.push(line(3, e));
                            } else if qr.is_empty() {
                                rows.push(line(3, "No text found"));
                            }
                        }
                    }
                }
            }
            InspectorSnapshot::Describe(panel) => {
                // 8 = such a heading without Ask.
                rows.push(line(if panel.asks { 0 } else { 8 }, panel.title));
                match &panel.body {
                    DescribeBody::NoPhoto => {}
                    DescribeBody::Idle(offer) => {
                        actions.push(button(rows.len(), offer));
                        rows.push((9, offer.label.into(), offer.key.clone()));
                    }
                    DescribeBody::Busy(what) => rows.push(line(3, what)),
                    DescribeBody::Ready(text) => rows.push(line(2, text)),
                    DescribeBody::Error(msg) => rows.push(line(3, msg)),
                    // 6 = a status line with something turning beside it.
                    DescribeBody::Waiting(text, by_itself) => {
                        rows.push(line(if *by_itself { 6 } else { 3 }, text))
                    }
                }
            }
            InspectorSnapshot::Details(panel) => {
                for r in &panel.rows {
                    match r {
                        // A bold span is a section header (kind 0); a non-bold span is a
                        // sub-header — the folder path under the filename (kind 4), rendered
                        // regular-weight and tucked directly beneath its header.
                        DetailRow::Span { text, bold } => {
                            rows.push(line(if *bold { 0 } else { 4 }, text))
                        }
                        DetailRow::Pair { label, value } => {
                            rows.push((1, label.clone(), value.clone()))
                        }
                        DetailRow::Chapter { row, time, title } => {
                            chapters.rows.push((rows.len(), *row));
                            rows.push((7, time.clone(), title.clone()));
                        }
                        // A Section is a bold kind-0 heading whose inline buttons (Copy prompt /
                        // Copy JSON|parameters, task #137) can't fit the flattened row tuple, so
                        // they ride the parallel `actions` channel keyed by row index —
                        // read back by the `…_row_action_*` accessors and rendered on the
                        // heading like the Describe tab's "Ask" button.
                        DetailRow::Section { text, actions: on } => {
                            let idx = rows.len();
                            for a in on {
                                actions.push((idx, a.label.clone(), a.action.id().to_string()));
                            }
                            rows.push(line(0, text));
                        }
                        // A Note is a label + italic muted explanation ("Prompt — assembled by
                        // X"): kind 5, rendered label + italic secondary so it can't be mistaken
                        // for the value itself.
                        DetailRow::Note { label, text } => {
                            rows.push((5, label.clone(), text.clone()))
                        }
                        // A wrapped paragraph (a generation prompt, task #137) is
                        // kind 2 — the body-paragraph row the Swift side already
                        // renders. On Details (tab 0) that takes the literal
                        // `Text` branch, not `MarkdownBlocksView`, so prompt
                        // punctuation is shown as typed rather than parsed as
                        // Markdown.
                        DetailRow::Body { text } => rows.push(line(2, text)),
                    }
                }
            }
        }
        ToolRows {
            version: None,
            rows,
            actions,
            chapters,
        }
    }

    fn actions_of(&self, row: usize) -> impl Iterator<Item = &(usize, String, String)> {
        self.actions.iter().filter(move |(r, _, _)| *r == row)
    }
}

/// A tool by its number on the bridge, which is the Inspector's tab number.
fn tool(number: u8) -> Option<Tool> {
    Tool::ALL.get(usize::from(number)).copied()
}

/// Each tool by itself (task #351). The app doesn't call any of these yet: it has the one tab, whose calls
/// are `inspector_…` and stay as they are.
impl AppCoreHandle {
    /// The app says which tools are on screen: bit 0 for Details, 1 for Text, 2 for Describe, 3 for the
    /// Transcript. The same bit in `by_command` says that somebody chose the tool, and it stays set while the
    /// tool is moved or joined to another. A tool that a layout brought has it clear, and begins nothing.
    /// It takes effect with the next tick.
    pub(crate) fn tools_present(&mut self, on_screen: u8, by_command: u8) {
        let bit = |bits: u8, t: Tool| bits & (1 << t.index()) != 0;
        let how = |t: Tool| match bit(by_command, t) {
            true => Shown::ByCommand,
            false => Shown::ByLayout,
        };
        let on = Tool::ALL.into_iter().filter(|&t| bit(on_screen, t));
        let on: Vec<(Tool, Shown)> = on.map(|t| (t, how(t))).collect();
        self.core.present_tools(&on);
    }

    /// Back to the Inspector's one tab.
    pub(crate) fn tools_present_one_panel(&mut self) {
        self.core.present_one_panel();
    }

    pub(crate) fn tool_on_screen(&self, number: u8) -> bool {
        tool(number).is_some_and(|t| self.core.tool_on_screen(t))
    }

    /// Goes up when a tool shows something else or is about another file. Only then is `tool_refresh` worth
    /// a call.
    pub(crate) fn tool_version(&self, number: u8) -> u64 {
        tool(number).map_or(0, |t| self.core.tool_version(t))
    }

    /// Bring one tool's rows up to date, for `tool_row_…`. `true` if they're others than before. It reads
    /// what the core kept at the last tick, so nothing is made for it there, and rows of the same version
    /// aren't laid out again. A tool that's off screen has none: what it had is let go of. No other tool's
    /// rows, actions or chapters are touched.
    ///
    /// One that came on screen since the last tick has nothing kept yet. The app refreshes right after the
    /// command that opened it, so the rows are made once for that, and it's never drawn empty. Have the
    /// core tick after it: then they're its own.
    pub(crate) fn tool_refresh(&mut self, number: u8) -> bool {
        let Some(t) = tool(number) else {
            return false;
        };
        let version = self.core.tool_version(t);
        let kept = &mut self.tool_rows[t.index()];
        match self.core.tool_shown(t) {
            None if self.core.tool_on_screen(t) => {
                let content = self.core.tool_snapshot(t);
                *kept = ToolRows::of(&content, self.core.listed_item());
                true
            }
            None => {
                let had = std::mem::take(kept);
                had.version.is_some() || !had.rows.is_empty()
            }
            Some(_) if kept.version == Some(version) => false,
            Some(content) => {
                // The item that this content is about, which is the one its chapters belong to. By now
                // another file can be on screen.
                *kept = ToolRows::of(content, self.core.tool_about(t));
                kept.version = Some(version);
                true
            }
        }
    }

    fn rows_of(&self, number: u8) -> Option<&ToolRows> {
        tool(number).map(|t| &self.tool_rows[t.index()])
    }

    fn row_of(&self, number: u8, i: usize) -> Option<&Row> {
        self.rows_of(number).and_then(|t| t.rows.get(i))
    }

    pub(crate) fn tool_row_count(&self, number: u8) -> usize {
        self.rows_of(number).map_or(0, |t| t.rows.len())
    }

    pub(crate) fn tool_row_kind(&self, number: u8, i: usize) -> u8 {
        self.row_of(number, i).map_or(0, |r| r.0)
    }

    pub(crate) fn tool_row_a(&self, number: u8, i: usize) -> String {
        self.row_of(number, i)
            .map(|r| r.1.clone())
            .unwrap_or_default()
    }

    pub(crate) fn tool_row_b(&self, number: u8, i: usize) -> String {
        self.row_of(number, i)
            .map(|r| r.2.clone())
            .unwrap_or_default()
    }

    /// The time of the chapter in row `i` of this tool was clicked (task #341). The rows may be from before
    /// another file came up: then the click does nothing.
    pub(crate) fn tool_go(&mut self, number: u8, i: usize) {
        let Some(ListedChapters { of, rows }) = self.rows_of(number).map(|t| &t.chapters) else {
            return;
        };
        let chapter = rows.iter().find(|(row, _)| *row == i);
        if let Some((of, &(_, chapter))) = of.zip(chapter) {
            self.core.go_to_listed_chapter(of, chapter);
        }
    }

    pub(crate) fn tool_row_action_count(&self, number: u8, i: usize) -> usize {
        self.rows_of(number).map_or(0, |t| t.actions_of(i).count())
    }

    pub(crate) fn tool_row_action_label(&self, number: u8, i: usize, j: usize) -> String {
        let action = self.rows_of(number).and_then(|t| t.actions_of(i).nth(j));
        action
            .map(|(_, label, _)| label.clone())
            .unwrap_or_default()
    }

    /// Its stable id, for `menu_action`.
    pub(crate) fn tool_row_action_id(&self, number: u8, i: usize, j: usize) -> String {
        let action = self.rows_of(number).and_then(|t| t.actions_of(i).nth(j));
        action.map(|(_, _, id)| id.clone()).unwrap_or_default()
    }

    /// The version of the Transcript's text, wherever that tool is: only when it's another one is the text
    /// worth fetching. 0 while the tool is off screen. (`transcript_version` asks the Inspector's tab.)
    pub(crate) fn tool_transcript_version(&self) -> u64 {
        match self.core.tool_shown(Tool::Transcript) {
            Some(InspectorSnapshot::Transcript(t)) => t.version,
            _ => 0,
        }
    }

    /// Why there's no text, if it can't be transcribed. (`transcript_trouble` asks the Inspector's tab.)
    pub(crate) fn tool_transcript_trouble(&self) -> bool {
        match self.core.tool_shown(Tool::Transcript) {
            Some(InspectorSnapshot::Transcript(t)) => matches!(t.state, TranscriptState::Failed(_)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::test_handle;
    use crate::AppCoreHandle;
    use blaze_app_core::contract::CoreEffect;
    use blaze_app_core::overlay::InspectorTab;
    use std::sync::Arc;
    use std::time::Duration;

    /// The caption has a heading with its file's name and Copy, and what's in the picture has one of its own then. Without one, all is as it was.
    #[test]
    fn a_caption_has_a_section_of_its_own() {
        use blaze_app_core::panels::{InspectorSnapshot, TextBody, TextPanel};
        let mut panel = TextPanel {
            caption: None,
            body: TextBody::Scanning,
            page_text: None,
            page_text_note: None,
        };
        let rows = |panel: &TextPanel| {
            let rows = super::ToolRows::of(&InspectorSnapshot::Text(panel.clone()), None);
            let words = rows.rows.into_iter().map(|(kind, a, _)| (kind, a));
            (words.collect::<Vec<_>>(), rows.actions)
        };
        let reading = (3, "Reading text…".to_string());
        assert_eq!(rows(&panel), (vec![reading.clone()], vec![]));
        panel.caption = Some(blaze_app_core::caption::Caption {
            name: "1.txt".into(),
            text: "a red boat".into(),
            more: false,
        });
        let (words, actions) = rows(&panel);
        let heading = |text: &str| (0, text.to_string());
        let caption = (2, "a red boat".to_string());
        assert_eq!(
            words,
            [
                heading("1.txt"),
                caption,
                heading("In the picture"),
                reading
            ]
        );
        assert_eq!(
            actions,
            [(0, "Copy".to_string(), super::COPY_CAPTION.to_string())]
        );
    }

    /// What Details know of a recording with three chapters. The middle one begins a second later in each item.
    fn chaptered(item: usize) -> blaze_app_core::app_core::ItemDetails {
        use blaze_decode::chapters::Chapter;
        let secs = Duration::from_secs;
        let facts = blaze_decode::AudioFacts {
            duration: Some(secs(4000)),
            chapters: vec![
                Chapter::new(secs(0), "Intro"),
                Chapter::new(secs(30 + item as u64), "Middle"),
                Chapter::new(secs(3661), "Mail"),
            ],
            ..Default::default()
        };
        let known = Some(facts.clone());
        let track = blaze_app_core::track_details::Track::new(
            &Default::default(),
            &facts,
            known,
            Vec::new,
            7,
        );
        let mut details = blaze_app_core::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(track);
        details
    }

    /// These files in a folder of their own, the first on screen. Recordings have chapters.
    fn showing(names: &[&str]) -> (tempfile::TempDir, AppCoreHandle) {
        let dir = tempfile::tempdir().unwrap();
        let paths = names.iter().map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"fLaC").unwrap();
            path
        });
        let mut h = test_handle(1000, 800, 2.0);
        h.core.source = Arc::new(blaze_source::FsSource::new(paths.collect()));
        h.core.displayed_item = Some(0);
        h.core.target_item = Some(0);
        for (item, name) in names.iter().enumerate() {
            if name.ends_with(".flac") {
                h.core.exif_cache.insert(item, chaptered(item));
            }
        }
        (dir, h)
    }

    /// The Inspector's rows, as Swift reads them.
    fn rows(h: &AppCoreHandle) -> Vec<(u8, String, String)> {
        let row = |i| {
            (
                h.inspector_row_kind(i),
                h.inspector_row_a(i),
                h.inspector_row_b(i),
            )
        };
        (0..h.inspector_row_count()).map(row).collect()
    }

    /// The chapters among them: which row, its time and its title.
    #[cfg(feature = "ffvideo")]
    fn chapters(rows: &[(u8, String, String)]) -> Vec<(usize, &str, &str)> {
        let mut found = Vec::new();
        for (i, (kind, time, title)) in rows.iter().enumerate() {
            if *kind == 7 {
                found.push((i, &time[..], &title[..]));
            }
        }
        found
    }

    /// Where playing was asked to begin or to go, in seconds.
    fn went_to(h: &mut AppCoreHandle) -> Vec<u64> {
        let effects = std::mem::take(&mut h.core.effects);
        let to = |e: &CoreEffect| match e {
            CoreEffect::StartAudio { start, .. } => Some(start.as_secs()),
            CoreEffect::SeekVideoAudio { position } => Some(position.as_secs()),
            _ => None,
        };
        effects.iter().filter_map(to).collect()
    }

    /// One tool's rows, as Swift reads them.
    fn tool_rows(h: &AppCoreHandle, tool: u8) -> Vec<(u8, String, String)> {
        let row = |i| {
            (
                h.tool_row_kind(tool, i),
                h.tool_row_a(tool, i),
                h.tool_row_b(tool, i),
            )
        };
        (0..h.tool_row_count(tool)).map(row).collect()
    }

    const DETAILS: u8 = 0;
    const TEXT: u8 = 1;
    const DESCRIBE: u8 = 2;
    const TRANSCRIPT: u8 = 3;

    fn text(kind: u8, text: &str) -> (u8, String, String) {
        (kind, text.to_string(), String::new())
    }

    // MARK: - Each tool by itself

    /// Somebody reads a description beside the chapters. When the description changes, its rows are laid out
    /// again, and the chapters stay as they are: their times still go where they say.
    #[test]
    #[cfg(feature = "ffvideo")] // a recording is one only in a build with FFmpeg
    fn refreshing_one_tool_leaves_anothers_rows_and_chapters_alone() {
        let (_dir, mut h) = showing(&["talk.flac"]);
        h.core
            .descriptions
            .insert(0, Ok("A talk about ferries.".into()));
        h.tools_present(1 << DETAILS | 1 << DESCRIBE, 1 << DETAILS);
        h.tick();
        assert!(h.tool_on_screen(DETAILS) && h.tool_on_screen(DESCRIBE));
        assert!(!h.tool_on_screen(TEXT) && !h.tool_on_screen(TRANSCRIPT));
        assert!(h.tool_refresh(DETAILS) && h.tool_refresh(DESCRIBE));
        let details = tool_rows(&h, DETAILS);
        let middle = chapters(&details)[1];
        assert_eq!((middle.1, middle.2), ("0:30", "Middle"));
        let described = [text(0, "Description"), text(2, "A talk about ferries.")];
        assert_eq!(tool_rows(&h, DESCRIBE), described);
        assert_eq!(
            h.tool_row_count(TEXT),
            0,
            "a tool that's off screen has no rows"
        );
        assert_eq!(
            h.inspector_row_count(),
            0,
            "and the one tab's rows are its own"
        );
        // Nothing changed: nothing is laid out again.
        h.tick();
        let versions = (h.tool_version(DETAILS), h.tool_version(DESCRIBE));
        assert!(!h.tool_refresh(DETAILS) && !h.tool_refresh(DESCRIBE));
        // Another description.
        h.core
            .descriptions
            .insert(0, Ok("Two people on a pier.".into()));
        h.tick();
        assert_eq!(h.tool_version(DETAILS), versions.0);
        assert_eq!(h.tool_version(DESCRIBE), versions.1 + 1);
        assert!(h.tool_refresh(DESCRIBE));
        assert_eq!(tool_rows(&h, DESCRIBE)[1], text(2, "Two people on a pier."));
        assert!(!h.tool_refresh(DETAILS));
        assert_eq!(tool_rows(&h, DETAILS), details);
        h.tool_go(DETAILS, middle.0);
        assert_eq!(went_to(&mut h), [30]);
        // The same row number in the other tool is no chapter.
        h.tool_go(DESCRIBE, middle.0);
        assert_eq!(went_to(&mut h), [] as [u64; 0]);
        // The one tab can be refreshed beside them, and takes nothing from them.
        h.core.panels.open_inspector(InspectorTab::Describe);
        h.inspector_refresh();
        assert_eq!(rows(&h)[1], text(2, "Two people on a pier."));
        assert_eq!(tool_rows(&h, DETAILS), details);
    }

    /// A photo's text beside its description: each has its rows. When the description comes, the text isn't
    /// laid out again, nor made again in the core.
    #[test]
    fn text_and_a_description_side_by_side() {
        let (_dir, mut h) = showing(&["photo.jpg"]);
        let read = blaze_app_core::image_text::ImageText {
            qr: Vec::new(),
            lines: vec!["Pier 4".into()],
            ocr_error: None,
            frame: Default::default(),
            whole: None,
        };
        h.core.recognized_text.insert(0, read);
        h.tools_present(1 << TEXT | 1 << DESCRIBE, 0);
        h.tick();
        assert!(h.tool_refresh(TEXT) && h.tool_refresh(DESCRIBE));
        assert_eq!(tool_rows(&h, TEXT), [text(2, "Pier 4")]);
        let idle = [
            text(0, "Description"),
            (9, "Describe".to_string(), "D".to_string()),
        ];
        assert_eq!(tool_rows(&h, DESCRIBE), idle);
        let made = h.core.tools.builds(blaze_app_core::tools::Tool::Text);
        h.core.descriptions.insert(0, Ok("A pier at dusk.".into()));
        h.tick();
        h.tick();
        assert!(!h.tool_refresh(TEXT) && h.tool_refresh(DESCRIBE));
        assert_eq!(tool_rows(&h, DESCRIBE)[1], text(2, "A pier at dusk."));
        assert_eq!(tool_rows(&h, TEXT), [text(2, "Pier 4")]);
        let text_tool = blaze_app_core::tools::Tool::Text;
        assert_eq!(
            h.core.tools.builds(text_tool),
            made,
            "the text wasn't made again"
        );
    }

    /// Another recording comes up while the chapters of the last one are still drawn. A click on one of
    /// those does nothing. Once the rows are the new recording's, a click goes to its chapter.
    #[test]
    #[cfg(feature = "ffvideo")] // a recording is one only in a build with FFmpeg
    fn a_row_from_before_cant_seek_another_recording() {
        let (_dir, mut h) = showing(&["one.flac", "two.flac"]);
        h.tools_present(1 << DETAILS, 1 << DETAILS);
        h.tick();
        assert!(h.tool_refresh(DETAILS));
        let before = h.tool_version(DETAILS);
        let old = tool_rows(&h, DETAILS);
        let middle = chapters(&old)[1].0;
        assert_eq!(chapters(&old)[1].1, "0:30");
        // The next one is on screen, and nobody has drawn its rows yet.
        h.core.displayed_item = Some(1);
        h.core.target_item = Some(1);
        h.tool_go(DETAILS, middle);
        assert_eq!(
            went_to(&mut h),
            [] as [u64; 0],
            "that row was the last one's"
        );
        // Refreshing before the core has looked changes nothing either: the rows are still the last one's.
        assert!(!h.tool_refresh(DETAILS));
        h.tool_go(DETAILS, middle);
        assert_eq!(went_to(&mut h), [] as [u64; 0]);
        h.tick();
        assert!(h.tool_version(DETAILS) > before, "it's about another file");
        assert!(h.tool_refresh(DETAILS));
        let new = tool_rows(&h, DETAILS);
        assert_eq!(chapters(&new)[1].1, "0:31");
        h.tool_go(DETAILS, chapters(&new)[1].0);
        assert_eq!(went_to(&mut h), [31]);
    }

    /// A Text tool that came with a layout has read nothing. Its row says how to begin, not "Reading text…"
    /// (#351). Chosen, it reads.
    #[test]
    fn text_that_a_layout_brought_has_a_row_that_says_how_to_read_it() {
        let (_dir, mut h) = showing(&["photo.jpg"]);
        h.tools_present(1 << TEXT, 0);
        h.tick();
        assert!(h.tool_refresh(TEXT));
        let how = [(9, "Read Text".to_string(), "T".to_string())];
        assert_eq!(tool_rows(&h, TEXT), how);
        h.tools_present(1 << TEXT, 1 << TEXT);
        h.tick();
        assert!(h.tool_refresh(TEXT));
        assert_eq!(tool_rows(&h, TEXT), [text(3, "Reading text…")]);
    }

    /// A tool that leaves the screen keeps nothing, here or in the core, and Tab hides them all.
    #[test]
    fn a_tool_thats_off_screen_has_no_rows() {
        let (_dir, mut h) = showing(&["talk.flac"]);
        h.tools_present(1 << DETAILS, 0);
        h.tick();
        assert!(h.tool_refresh(DETAILS));
        assert!(h.tool_row_count(DETAILS) > 0);
        h.tools_present(0, 0);
        h.tick();
        assert!(!h.tool_on_screen(DETAILS));
        assert!(h.tool_refresh(DETAILS), "its rows are let go of");
        assert_eq!(h.tool_row_count(DETAILS), 0);
        assert!(!h.tool_refresh(DETAILS));
        h.tool_go(DETAILS, 3);
        assert_eq!(went_to(&mut h), [] as [u64; 0]);
        // Back on screen, and then hidden with Tab.
        h.tools_present(1 << DETAILS, 0);
        h.tick();
        assert!(h.tool_refresh(DETAILS) && h.tool_row_count(DETAILS) > 0);
        h.core.panels.hidden = true;
        h.tick();
        assert!(!h.tool_on_screen(DETAILS) && h.tool_refresh(DETAILS));
        assert_eq!(h.tool_row_count(DETAILS), 0);
        // A number that's no tool is nothing at all.
        assert!(!h.tool_refresh(9) && !h.tool_on_screen(9));
        assert_eq!((h.tool_version(9), h.tool_row_count(9)), (0, 0));
    }

    /// A tool that came on screen since the core last ticked has nothing kept there yet. The app refreshes right
    /// after the command that opened it, so its rows are made once for that: it's never drawn empty.
    #[test]
    fn a_tool_thats_just_come_on_screen_has_its_rows_at_once() {
        let (_dir, mut h) = showing(&["photo.jpg"]);
        let read = blaze_app_core::image_text::ImageText {
            qr: Vec::new(),
            lines: vec!["Pier 4".into()],
            ocr_error: None,
            frame: Default::default(),
            whole: None,
        };
        h.core.recognized_text.insert(0, read);
        h.core.panels.open_inspector(InspectorTab::Text);
        // No tick yet.
        let text_tool = blaze_app_core::tools::Tool::Text;
        assert!(h.tool_on_screen(TEXT) && h.core.tool_shown(text_tool).is_none());
        assert!(h.tool_refresh(TEXT));
        assert_eq!(tool_rows(&h, TEXT), [text(2, "Pier 4")]);
        // Once the core has kept them they're its own, and then they aren't laid out again.
        h.tick();
        assert!(h.tool_refresh(TEXT));
        assert_eq!(tool_rows(&h, TEXT), [text(2, "Pier 4")]);
        assert!(!h.tool_refresh(TEXT));
        // Closed before the core ticked again: the rows are let go of, and the app hears of it.
        h.core.panels.open_inspector(InspectorTab::Details);
        assert!(h.tool_refresh(DETAILS) && h.tool_row_count(DETAILS) > 0);
        h.core.panels.open_inspector(InspectorTab::Text);
        h.tick();
        assert!(
            h.tool_refresh(DETAILS),
            "they were made for a tool that's gone again"
        );
        assert_eq!(h.tool_row_count(DETAILS), 0);
    }

    /// What the app says reaches the core as it was said: which tools, and which of them somebody chose.
    #[test]
    fn the_apps_word_about_its_tools_reaches_the_core() {
        use blaze_app_core::tools::{Shown, Tool};
        let (_dir, mut h) = showing(&["talk.flac"]);
        assert!(h.core.tools.presented().is_none(), "the one tab");
        h.tools_present(1 << DETAILS | 1 << TRANSCRIPT, 1 << TRANSCRIPT | 1 << TEXT);
        let said = [
            (Tool::Details, Shown::ByLayout),
            (Tool::Transcript, Shown::ByCommand),
        ];
        assert_eq!(h.core.tools.presented(), Some(&said[..]));
        // The Transcript has a view of its own, and no rows.
        h.tick();
        assert!(h.tool_on_screen(TRANSCRIPT));
        h.tool_refresh(TRANSCRIPT);
        assert_eq!(h.tool_row_count(TRANSCRIPT), 0);
        // Its text has a version wherever it is, and it says when there's none to be had, as the tab does.
        use blaze_app_core::panels::{InspectorSnapshot, TranscriptState};
        let InspectorSnapshot::Transcript(fresh) = h.core.tool_snapshot(Tool::Transcript) else {
            unreachable!("the Transcript shows a transcript");
        };
        let trouble = matches!(fresh.state, TranscriptState::Failed(_));
        assert_eq!(h.tool_transcript_version(), fresh.version);
        assert_eq!(h.tool_transcript_trouble(), trouble);
        h.tools_present_one_panel();
        assert!(h.core.tools.presented().is_none());
        h.tick();
        assert_eq!(h.tool_transcript_version(), 0, "off screen");
        assert!(!h.tool_transcript_trouble());
    }

    // MARK: - The one tab, as it is

    #[test]
    #[cfg(feature = "ffvideo")] // a recording is one only in a build with FFmpeg
    fn the_one_tab_lists_a_recordings_chapters_and_a_click_goes_there() {
        let (_dir, mut h) = showing(&["talk.flac"]);
        h.core.panels.open_inspector(InspectorTab::Details);
        h.inspector_refresh();
        let all = rows(&h);
        let listed = chapters(&all);
        let times: Vec<_> = listed
            .iter()
            .map(|&(_, time, title)| (time, title))
            .collect();
        assert_eq!(
            times,
            [("0:00", "Intro"), ("0:30", "Middle"), ("1:01:01", "Mail")]
        );
        h.inspector_go(listed[1].0);
        assert_eq!(went_to(&mut h), [30]);
        // A row that's no chapter does nothing.
        h.inspector_go(0);
        assert_eq!(went_to(&mut h), [] as [u64; 0]);
    }

    #[test]
    fn the_one_tab_shows_text_and_a_description_as_rows() {
        let (_dir, mut h) = showing(&["photo.jpg"]);
        h.core.panels.open_inspector(InspectorTab::Text);
        h.inspector_refresh();
        assert_eq!(rows(&h), [text(3, "Reading text…")]);
        let read = blaze_app_core::image_text::ImageText {
            qr: vec!["https://example.org".into()],
            lines: vec!["Pier 4".into(), "Closes at nine".into()],
            ocr_error: None,
            frame: Default::default(),
            whole: None,
        };
        h.core.recognized_text.insert(0, read);
        h.inspector_refresh();
        assert_eq!(
            rows(&h),
            [
                text(2, "QR code → https://example.org"),
                text(2, "Pier 4"),
                text(2, "Closes at nine")
            ]
        );
        h.core.panels.open_inspector(InspectorTab::Describe);
        h.inspector_refresh();
        assert_eq!(
            rows(&h),
            [
                text(0, "Description"),
                (9, "Describe".to_string(), "D".to_string())
            ]
        );
        h.core.descriptions.insert(0, Ok("A pier at dusk.".into()));
        h.inspector_refresh();
        assert_eq!(
            rows(&h),
            [text(0, "Description"), text(2, "A pier at dusk.")]
        );
        // The Transcript has a view of its own, and no rows.
        h.core.panels.open_inspector(InspectorTab::Transcript);
        h.inspector_refresh();
        assert!(h.core.inspector_tab() != InspectorTab::Transcript || rows(&h).is_empty());
    }
}
