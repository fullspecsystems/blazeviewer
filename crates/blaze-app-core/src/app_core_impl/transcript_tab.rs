//! **The Transcript tab** (task #293): which tabs the sidebar has for the file on screen, the transcript as
//! something to read, and a click in it. The text itself is [`crate::transcription::text`], and what's heard
//! comes from the job in [`super::transcription`].

use super::*;
use crate::panels::{TranscriptPanel, TranscriptState};
use crate::transcription::text::Page;
use crate::video::format_video_duration;

/// The text on screen, for as long as the tab is open.
#[derive(Debug, Default)]
pub struct Reading {
    page: Page,
    /// What it was made from: the item, the transcript's own number, and how many chapters there were.
    of: Option<(usize, String, u64, usize)>,
    /// Another number with every change of the text.
    version: u64,
}

impl AppCore {
    /// The tabs for the file on screen. Text and Describe are about pictures, and Transcript is about sound.
    pub fn inspector_tabs(&self) -> Vec<InspectorTab> {
        use InspectorTab::*;
        let item = self.displayed_item;
        let sound = item.is_some_and(|i| self.item_is_audio(i));
        let film = item.is_some_and(|i| self.item_is_video(i));
        // Without an engine that works here there's nothing it could show.
        let words = (sound || film) && self.transcription_available();
        let mut tabs = vec![Details];
        if !sound || !words {
            tabs.extend([Text, Describe]);
        }
        if words {
            tabs.push(Transcript);
        }
        tabs
    }

    /// The one that's shown. The choice stays when a file hasn't got it, for the next one that has.
    pub fn inspector_tab(&self) -> InspectorTab {
        let chosen = self.panels.inspector.unwrap_or(InspectorTab::Details);
        let tabs = self.inspector_tabs();
        match chosen {
            chosen if tabs.contains(&chosen) => chosen,
            _ => InspectorTab::Details,
        }
    }

    /// `W`: open the Transcript tab, or close it when it's open.
    pub fn toggle_transcript(&mut self) {
        if !self.transcription_available() {
            self.show_toast("Transcripts aren't available on this computer");
        } else if !self.inspector_tabs().contains(&InspectorTab::Transcript) {
            self.show_toast("Only videos and recordings have a transcript");
        } else {
            self.panels.toggle_inspector(InspectorTab::Transcript);
            self.refresh_slot();
        }
    }

    /// Whether someone is looking at the transcript.
    pub(super) fn transcript_open(&self) -> bool {
        self.inspector_panel_visible() && self.inspector_tab() == InspectorTab::Transcript
    }

    /// What the open tab is about, and where it's heard: from the beginning when it isn't playing, and once more
    /// from there after its end. It can be read all the same.
    pub(super) fn read_now(&self) -> Option<(usize, Duration)> {
        let open = self.transcript_open().then_some(self.displayed_item);
        self.heard_now()
            .or_else(|| Some((open.flatten()?, Duration::ZERO)))
    }

    /// Keep the text up to date while it's on screen, and let go of it when it isn't.
    pub(super) fn tick_transcript_tab(&mut self) {
        // An open tab wants the whole file, not only the minute ahead (#293).
        let open = self.transcript_open();
        self.transcribe_whole(open);
        let item = self.displayed_item.filter(|_| open);
        let Some(item) = item else {
            if self.reading.of.take().is_some() {
                self.reading.page = Page::default();
                self.reading.version += 1;
            }
            return;
        };
        let chapters = self.video_chapters();
        let model = self.transcription_models().1.unwrap_or_default();
        let now = self.current_transcript().map_or(0, |t| t.version());
        let of = Some((item, model, now, chapters.len()));
        if self.reading.of == of {
            return;
        }
        let page = self
            .current_transcript()
            .map(|t| Page::of_words(t.words(), t.done(), chapters));
        self.reading.page = page.unwrap_or_default();
        self.reading.of = of;
        self.reading.version += 1;
    }

    /// The text, in paragraphs.
    pub fn transcript_page(&self) -> &Page {
        &self.reading.page
    }

    pub(super) fn transcript_panel(&self) -> TranscriptPanel {
        let done = self.current_transcript().map(|t| t.done().as_slice());
        let done = done
            .unwrap_or_default()
            .iter()
            .map(|(from, to)| *to - *from)
            .sum();
        let (_, model) = self.transcription_models();
        let trouble = self
            .transcription
            .unusable
            .as_ref()
            .map(|(_, why)| why.clone());
        let state = match trouble {
            Some(why) => TranscriptState::Failed(why),
            None if !self.reading.page.is_empty() => TranscriptState::Text,
            None => TranscriptState::Listening,
        };
        TranscriptPanel {
            state,
            version: self.reading.version,
            done,
            length: self.transcript_length(),
            model,
        }
    }

    fn transcript_length(&self) -> Option<Duration> {
        let song = self.audio_bar().and_then(|a| a.length);
        song.or_else(|| self.displayed_movie()?.duration())
            .or_else(|| self.transcribed_spans().1)
    }

    /// The sentence that's heard now: its paragraph, and from where to where in that, in bytes.
    pub fn transcript_here(&self) -> Option<(usize, usize, usize)> {
        let (_, heard) = self.heard_now()?;
        let (paragraph, sentence) = self.reading.page.at(heard)?;
        let sentences = &self.reading.page.paragraphs[paragraph].sentences;
        let from: usize = sentences[..sentence].iter().map(|s| s.text.len()).sum();
        let text = &sentences[sentence].text;
        let space = text.len() - text.trim_start().len();
        Some((paragraph, from + space, from + text.len()))
    }

    /// Go to the word at `offset` bytes into a paragraph.
    pub fn transcript_go(&mut self, paragraph: usize, offset: usize) {
        let Some(p) = self.reading.page.paragraphs.get(paragraph) else {
            return;
        };
        let at = p.time_at(offset);
        self.go_to_time(at);
    }

    /// Where `what` is said: how often, and the first places as a list, each with a heading where a chapter
    /// begins in it, and its time.
    pub fn transcript_find(&self, what: &str) -> (usize, Vec<TranscriptPlace>) {
        let places = self.reading.page.find(what);
        // A single letter is said tens of thousands of times in a book.
        let first = &places[..places.len().min(LISTED)];
        let excerpts = self.reading.page.excerpts(first).into_iter();
        let list = excerpts.map(|e| TranscriptPlace {
            heading: e.chapter.map(|c| self.chapter_heading(c)),
            time: clock(e.at),
            excerpt: e,
        });
        (places.len(), list.collect())
    }

    /// Go to a place in the film or the recording on screen, such as one from the list.
    pub fn transcript_go_to(&mut self, at: Duration) {
        self.go_to_time(at);
    }

    fn chapter_heading(&self, chapter: usize) -> String {
        let chapters = self.video_chapters();
        match chapters.get(chapter).map(|c| c.title.trim()) {
            Some(title) if !title.is_empty() => format!("{} · {title}", chapter + 1),
            _ => format!("Chapter {}", chapter + 1),
        }
    }

    /// For each paragraph: the heading above it ("3 · The Manual"), if a chapter begins there, and its time.
    pub fn transcript_headings(&self) -> Vec<(Option<String>, String)> {
        let paragraphs = self.reading.page.paragraphs.iter();
        paragraphs
            .map(|p| {
                let heading = p.chapter.map(|c| self.chapter_heading(c));
                (heading, clock(p.start()))
            })
            .collect()
    }

    /// How much of it is transcribed, from 0 to 1. `None` when all of it is, or when nobody knows its length.
    pub fn transcript_progress(&self) -> Option<f64> {
        let panel = self.transcript_panel();
        let length = panel.length.filter(|l| !l.is_zero())?;
        let all = panel.done + Duration::from_secs(1) >= length;
        (!all).then(|| panel.done.as_secs_f64() / length.as_secs_f64())
    }

    /// The line under the text: "46:20 of 1:17:52 transcribed".
    pub fn transcript_status(&self) -> String {
        let panel = self.transcript_panel();
        match (panel.state, panel.length) {
            (TranscriptState::Failed(why), _) => why,
            // The last words are rarely at the very end.
            (_, Some(length)) if panel.done + Duration::from_secs(1) >= length => {
                "All transcribed".into()
            }
            (TranscriptState::Listening, _) if panel.done.is_zero() => "Listening…".into(),
            (_, Some(length)) => {
                let length = format_video_duration(length); // as in the play controls
                format!("{} of {length} transcribed", clock(panel.done))
            }
            (_, None) => format!("{} transcribed", clock(panel.done)),
        }
    }

    /// All of it, with headings and times, to the clipboard.
    pub fn copy_transcript(&mut self) {
        if self.reading.page.is_empty() {
            self.show_toast("Nothing to copy");
            return;
        }
        let text = self.reading.page.to_text(self.video_chapters());
        let toast = Some("Copied transcript".to_string());
        let text = contract::ClipboardPayload::Text { text, toast };
        self.effects
            .push(contract::CoreEffect::WriteClipboard(text));
    }
}

/// How many places a search lists.
const LISTED: usize = 1_000;

/// A place that was found, for the list.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptPlace {
    pub heading: Option<String>,
    pub time: String,
    pub excerpt: crate::transcription::text::Excerpt,
}

/// "24:02", and never a second ahead of what's said there.
fn clock(at: Duration) -> String {
    format_video_duration(Duration::from_secs(at.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::effects;
    use super::super::transcription::tests::{playing, until, FakeHost};
    use super::*;
    use crate::app_core_impl::test_support::photos_named;
    use crate::transcription::fake::Behaviour;

    fn tabs(core: &AppCore) -> (Vec<InspectorTab>, InspectorTab) {
        (core.inspector_tabs(), core.inspector_tab())
    }

    #[test]
    fn each_kind_of_file_has_its_tabs_and_the_choice_stays() {
        use InspectorTab::*;
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 0.0);
        core.source = photos_named(&["song.flac", "film.mp4", "photo.jpg"]);
        core.panels.open_inspector(Transcript);
        assert_eq!(tabs(&core), (vec![Details, Transcript], Transcript));
        core.displayed_item = Some(2);
        assert_eq!(tabs(&core), (vec![Details, Text, Describe], Details));
        core.displayed_item = Some(1);
        assert_eq!(
            tabs(&core),
            (vec![Details, Text, Describe, Transcript], Transcript)
        );
        // Someone who reads the text in photos hasn't asked for a song's.
        core.panels.open_inspector(Text);
        assert_eq!(core.inspector_tab(), Text);
        core.displayed_item = Some(0);
        assert_eq!(core.inspector_tab(), Details);
        // Without an engine it's as it was.
        core.set_transcriber(None);
        assert_eq!(tabs(&core), (vec![Details, Text, Describe], Text));
    }

    #[test]
    fn w_opens_it_and_closes_it_and_so_does_t_on_a_song() {
        use InspectorTab::*;
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 0.0);
        core.native_inspector = true;
        core.source = photos_named(&["song.flac", "film.mp4", "photo.jpg"]);
        let shown = |core: &mut AppCore, item: usize, action: Action| {
            core.displayed_item = Some(item);
            core.dispatch_action(action);
            core.inspector_panel_visible().then(|| core.inspector_tab())
        };
        for action in [Action::ShowTranscript, Action::ShowImageText] {
            assert_eq!(shown(&mut core, 0, action), Some(Transcript), "{action:?}");
            assert_eq!(shown(&mut core, 0, action), None, "{action:?}");
        }
        assert_eq!(shown(&mut core, 1, Action::ShowImageText), Some(Text));
        assert_eq!(
            shown(&mut core, 1, Action::ShowTranscript),
            Some(Transcript)
        );
        // Tab hid it: the key shows it again.
        core.panels.hidden = true;
        assert_eq!(
            shown(&mut core, 1, Action::ShowTranscript),
            Some(Transcript)
        );
        assert_eq!(shown(&mut core, 1, Action::ShowTranscript), None);
        // A photo has none, and a song has no picture. It says so, and opens nothing.
        effects(&mut core);
        assert_eq!(shown(&mut core, 2, Action::ShowTranscript), None);
        assert_eq!(shown(&mut core, 0, Action::DescribeImage), None);
        core.set_transcriber(None);
        assert_eq!(shown(&mut core, 1, Action::ShowTranscript), None);
    }

    #[test]
    fn racing_through_a_folder_transcribes_nothing() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 0.0);
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        core.transcription.passing_by = true;
        core.tick_transcription();
        assert!(core.current_transcript().is_none() && host.sounds_held() == 0);
        core.transcription.passing_by = false;
        assert!(until(&mut core, |c| c.current_transcript().is_some()));
    }

    #[test]
    fn the_open_tab_is_read_and_a_click_goes_there() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 12.0);
        core.native_inspector = true;
        core.tick();
        assert!(core.current_transcript().is_none(), "nobody asked");
        core.panels.open_inspector(InspectorTab::Transcript);
        assert!(until(&mut core, |c| c
            .current_transcript()
            .is_some_and(|t| t.version() > 0)));
        core.tick();
        assert!(!core.transcript_page().is_empty());
        assert_eq!(core.transcript_panel().state, TranscriptState::Text);
        let (paragraph, from, to) = core.transcript_here().expect("something is said");
        let text = core.transcript_page().paragraphs[paragraph].text();
        assert!(!text[from..to].starts_with(' ') && to > from);
        effects(&mut core);
        let last = text.rfind(' ').unwrap() + 1;
        let at = core.transcript_page().paragraphs[paragraph].time_at(last);
        core.transcript_go(paragraph, last);
        assert_eq!(core.heard_now().map(|h| h.1), Some(at));
        core.transcript_go(1_000, 0);
        effects(&mut core);
        core.copy_transcript();
        let copied = effects(&mut core).into_iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text),
            _ => None,
        });
        assert!(copied.is_some_and(|c| c.contains(&text)));
        let (count, list) = core.transcript_find("w");
        assert!(count > 10 && list.len() == count, "{count}");
        core.transcript_go_to(list[3].excerpt.at);
        assert_eq!(core.heard_now().map(|h| h.1), Some(list[3].excerpt.at));
        let status = core.transcript_status();
        assert!(status.ends_with("transcribed"), "{status}");
        let headings = core.transcript_headings();
        assert!(
            headings.len() == core.transcript_page().paragraphs.len() && headings[0].0.is_none()
        );
        // After the end it's still there to read.
        core.stop_audio();
        assert!(core.heard_now().is_none());
        core.tick();
        let page = core.transcript_page().to_text(&[]);
        assert!(page.contains(&text), "{:?}", core.transcript_panel());
        // It's let go of when it's closed.
        let version = core.transcript_panel().version;
        core.panels.inspector = None;
        core.tick();
        assert!(core.transcript_page().is_empty() && core.transcript_panel().version != version);
    }
}
