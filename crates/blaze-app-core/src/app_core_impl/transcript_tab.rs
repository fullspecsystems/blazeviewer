//! **The Transcript tab** (task #293): which tabs the sidebar has for the file on screen, the transcript as
//! something to read, and a click in it. The text itself is [`crate::transcription::text`].
//!
//! It comes from the film's own subtitles when it has some in text, because somebody has written them with care
//! and they cost nothing. Otherwise, and for every recording, it's what the job in [`super::transcription`] hears.

use super::*;
use crate::media_details::ProbeState;
use crate::panels::{TranscriptPanel, TranscriptState};
use crate::song_file::SongFile;
use crate::subtitle_engine::TrackText;
use crate::tools::{Shown, Tool};
use crate::transcription::text::Page;
use crate::video::format_video_duration;
#[cfg(test)]
use crate::video::VideoInput;
use blaze_decode::tracks::{MediaTrack, MediaTrackCatalog, TrackId, TrackLocator};

/// Where the text comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFrom {
    /// Nobody has looked yet whether the film has subtitles.
    NotKnown,
    /// One of the file's own subtitle tracks.
    Track(TrackId),
    /// What an engine hears.
    Speech,
    /// What's written in a karaoke song's pictures (task #425).
    Karaoke,
}

/// The text on screen, for as long as the tab is open.
#[derive(Default)]
pub struct Reading {
    page: Page,
    /// What it was made from: the item, where the text comes from, how much of that there was, and how many
    /// chapters there were. And what was known about who speaks.
    of: Option<(usize, String, u64, usize, u64)>,
    /// Another number with every change of the text.
    version: u64,
    /// Another text than Blaze would take, chosen for this item of this folder.
    chosen: Option<(usize, u64, TextFrom)>,
    /// The file's own subtitles, while they're being read and after.
    own: Option<TrackText>,
    /// Up to where they've been read. `None`: all of them.
    own_until: Option<Duration>,
    /// None of them has been read, nothing is reading them and nobody asked: the tool came with a layout.
    own_waits: bool,
    /// When the page was last made, since they come in small bits.
    made: Option<Instant>,
    /// The words of karaoke songs.
    pub(super) lyrics: crate::karaoke_lyrics::LyricsDesk,
}

impl std::fmt::Debug for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reading")
            .field("of", &self.of)
            .finish_non_exhaustive()
    }
}

impl AppCore {
    /// Which tools the file on screen has something for, in [`Tool::ALL`]'s order. Text is about pictures, Describe about those and about texts,
    /// and Transcript is about sound.
    pub(super) fn item_has(&self) -> [bool; 4] {
        let item = self.displayed_item;
        let sound = item.is_some_and(|i| self.item_is_audio(i));
        let silent = sound && item.is_some_and(|i| self.is_module(i)); // nobody speaks in a tracker module
        let film = item.is_some_and(|i| self.item_is_video(i));
        // A shell that draws the tab has a host for the engines, even where none of them works.
        let shell = self.transcription.host.is_some();
        let own = item.is_some_and(|i| !self.own_texts(i).is_empty());
        let lyrics = || item.is_some_and(|i| self.has_lyrics(i));
        // The words of a karaoke song need no engine, so they're there in every build.
        let words = lyrics()
            || shell && !silent && (sound || film) && (own || self.transcription_available());
        // A text file has its words on the screen, and Describe sums them up.
        let pictures = !sound || !words;
        let text = item.is_some_and(|i| self.item_is_text(i));
        [true, pictures && !text, pictures, words]
    }

    /// The tabs for the file on screen.
    pub fn inspector_tabs(&self) -> Vec<InspectorTab> {
        let has = self.item_has();
        let tools = Tool::ALL.into_iter().filter(|t| has[t.index()]);
        tools.map(Tool::tab).collect()
    }

    /// The one that's shown. The choice stays when a file hasn't got it, for the next one that has.
    pub fn inspector_tab(&self) -> InspectorTab {
        let chosen = self.panels.inspector.unwrap_or(InspectorTab::Details);
        match self.item_has()[Tool::from(chosen).index()] {
            true => chosen,
            false => InspectorTab::Details,
        }
    }

    /// `W`: open the Transcript tab, or close it when it's open.
    pub fn toggle_transcript(&mut self) {
        // Whether a film has subtitles may take a moment to find out. Then the tab comes with them.
        let item = self.displayed_item.filter(|&i| self.item_is_video(i));
        let not_known = self.transcription.host.is_some()
            && item.is_some_and(|i| self.text_from(i) == TextFrom::NotKnown);
        if !not_known && !self.inspector_tabs().contains(&InspectorTab::Transcript) {
            let media = |i| self.item_is_audio(i) || self.item_is_video(i);
            let could = self.displayed_item.is_some_and(media);
            let tracker = self.displayed_item.is_some_and(|i| self.is_module(i));
            self.show_toast(match could {
                _ if tracker => "Tracker music has no transcript",
                true => self.no_engine_yet(),
                false => "Only videos and recordings have a transcript",
            });
        } else {
            self.panels.toggle_inspector(InspectorTab::Transcript);
            self.refresh_slot();
        }
    }

    /// Whether someone is looking at the transcript.
    pub(super) fn transcript_open(&self) -> bool {
        self.tool_shows(Tool::Transcript)
    }

    /// Somebody asked for the transcript, and it's on screen. One that a layout put there is read as far as
    /// there's something, and begins nothing.
    pub(super) fn transcript_asked_for(&self) -> bool {
        self.tool_asked_for(Tool::Transcript)
    }

    /// What the open tab is about, and where it's heard: from the beginning when it isn't playing, and once more
    /// from there after its end. It can be read all the same.
    pub(super) fn read_now(&self) -> Option<(usize, Duration)> {
        let open = self.transcript_asked_for().then_some(self.displayed_item);
        self.heard_now()
            .or_else(|| Some((open.flatten()?, Duration::ZERO)))
    }

    /// The file's subtitles that can be read as text: not pictures, and not only the signs.
    fn own_texts(&self, item: usize) -> Vec<&MediaTrack> {
        let Some(catalog) = self.media_tracks(item) else {
            return Vec::new();
        };
        let inside = |l: &TrackLocator| matches!(l, TrackLocator::FfStream(_));
        let beside = |l: &TrackLocator| matches!(l, TrackLocator::Sidecar(_));
        let here = |l: &TrackLocator| beside(l) || (cfg!(feature = "ffprobe") && inside(l));
        let tracks = catalog.subtitles.tracks.iter().filter(|t| {
            catalog.locator(t.id).is_some_and(here)
                && t.capability.is_renderable_text()
                && !t.flags.forced
        });
        tracks.collect()
    }

    fn media_tracks(&self, item: usize) -> Option<&MediaTrackCatalog> {
        self.subtitle_catalog(item)
    }

    /// Whether it's a karaoke song, which has its words in its pictures.
    fn has_lyrics(&self, item: usize) -> bool {
        self.is_karaoke(item)
    }

    /// Where the text of `item` comes from.
    fn text_from(&self, item: usize) -> TextFrom {
        // Nobody sings on the disc, so there's nothing to hear.
        if self.has_lyrics(item) {
            return TextFrom::Karaoke;
        }
        if let Some((of, gen, from)) = self.reading.chosen {
            if (of, gen) == (item, self.details_gen) {
                return from;
            }
        }
        // The transcription is what's on screen: the same words here.
        if self.item_is_audio(item) || self.transcription_shown(item) {
            return TextFrom::Speech;
        }
        let probed = self.exif_cache.get(&item).map(|d| d.probe_state);
        let unknown = matches!(probed, None | Some(ProbeState::Loading));
        if unknown && !self.is_photos_video(item) {
            return TextFrom::NotKnown;
        }
        let own = self.own_texts(item);
        let Some(first) = own.first() else {
            return TextFrom::Speech;
        };
        let catalog = self.media_tracks(item);
        let audio =
            catalog.and_then(|c| crate::subtitle::selected_audio_language(c, self.audio_active));
        // What somebody picked for the screen, then the language that's spoken, then what would be shown.
        let mut on = self.subtitles.selection.clone();
        let by_hand = on.preference.is_some();
        on.enabled = true;
        let shown = catalog.and_then(|c| on.resolve(c, audio));
        let shown = shown.map(|t| t.id);
        let shown = shown.filter(|id| own.iter().any(|o| o.id == *id));
        let spoken = own
            .iter()
            .find(|t| audio.is_some_and(|audio| crate::subtitle::same_language(t, audio)));
        let spoken = spoken.map(|t| t.id);
        let id = match by_hand {
            true => shown.or(spoken),
            false => spoken.or(shown),
        };
        TextFrom::Track(id.unwrap_or(first.id))
    }

    /// Whether the open tab wants the speech recognized: one that somebody opened. Hearing is analysis, and a
    /// layout alone can't ask for it.
    pub(super) fn wants_speech(&self) -> bool {
        let item = self.displayed_item.filter(|_| self.transcript_asked_for());
        item.is_some_and(|i| self.text_from(i) == TextFrom::Speech)
    }

    /// The file's own texts to choose from, by name, and which one is shown, if one is.
    pub fn transcript_tracks(&self) -> Vec<(TrackId, String, bool)> {
        let Some(item) = self.displayed_item else {
            return Vec::new();
        };
        let now = self.text_from(item);
        let name = |t: &&MediaTrack| {
            let shown = now == TextFrom::Track(t.id);
            (t.id, crate::tracks::track_summary(t), shown)
        };
        self.own_texts(item).iter().map(name).collect()
    }

    /// Whether the tab can offer to transcribe a file that has its own subtitles: there's a model, or one can be
    /// downloaded, which choosing it then says.
    pub fn transcript_offers_speech(&self) -> bool {
        self.transcription_available() || self.needs_a_model().is_some()
    }

    /// Why nothing is heard without a model.
    fn no_engine_yet(&self) -> &'static str {
        self.needs_a_model()
            .unwrap_or("Transcripts aren't available on this computer")
    }

    /// Read this text of the file on screen, or have its speech recognized.
    pub fn choose_transcript(&mut self, from: TextFrom) {
        self.reading.chosen = self.displayed_item.map(|i| (i, self.details_gen, from));
    }

    /// Keep the text up to date while it's on screen, and let go of it when it isn't. Returns when to look
    /// again.
    pub(super) fn tick_transcript_tab(&mut self) -> Option<Instant> {
        let before = self.reading.version;
        let next = self.renew_transcript();
        // The core has already looked at the panel in this tick, so another text is only seen with the next one.
        let news = self.reading.version != before;
        news.then_some(self.now).or(next)
    }

    fn renew_transcript(&mut self) -> Option<Instant> {
        self.reading.own_waits = false;
        if self.tool_wanted(Tool::Transcript) && !self.transcription.passing_by {
            // Without an engine, whether there's a tab at all depends on the film's subtitles.
            let film = self.displayed_item.filter(|&i| self.item_is_video(i));
            if let Some(i) = film {
                self.ensure_exif_cached(i);
            }
        }
        let how = self.tool_shown_how(Tool::Transcript);
        let item = self.displayed_item.filter(|_| how.is_some());
        let from = item.map(|i| self.text_from(i));
        // An open tab wants the whole file, not only the minute ahead (#293), when somebody opened it.
        let asked = how == Some(Shown::ByCommand);
        self.transcribe_whole(asked && from == Some(TextFrom::Speech));
        if from != Some(TextFrom::Karaoke) {
            self.reading.lyrics.leave();
        }
        let (Some(item), Some(from)) = (item, from) else {
            self.reading.own = None;
            if self.reading.of.take().is_some() {
                self.reading.page = Page::default();
                self.reading.version += 1;
            }
            return None;
        };
        if self.reading.of.as_ref().is_some_and(|of| of.0 != item) {
            // Its own words may take a while, or never come.
            (self.reading.page, self.reading.of) = (Page::default(), None);
            self.reading.version += 1;
        }
        if let TextFrom::Track(track) = from {
            return self.read_own(item, track, asked);
        }
        if from == TextFrom::Karaoke {
            return self.read_lyrics(item, asked);
        }
        (self.reading.own, self.reading.own_until) = (None, None);
        let model = self.transcription_models().1.unwrap_or_default();
        let heard = self
            .current_transcript()
            .filter(|_| from == TextFrom::Speech);
        let now = heard.map_or(0, |t| t.version());
        let chapters = self.video_chapters();
        let who = self.transcription.speakers.version();
        let of = (item, model, now, chapters.len(), who);
        if self.reading.of.as_ref() != Some(&of) {
            let turns = self.speaker_turns(item);
            let page = heard.map(|t| Page::of_talk(t.words(), t.done(), chapters, turns));
            self.show_page(page.unwrap_or_default(), of);
        }
        (from == TextFrom::NotKnown).then(|| self.now + LOOK)
    }

    /// The words of a karaoke song, as far as they've been read.
    fn read_lyrics(&mut self, item: usize, asked: bool) -> Option<Instant> {
        let which = (self.details_gen, item);
        self.reading.own = None;
        if asked && !self.transcription.passing_by {
            let source = self.source.clone();
            self.reading.lyrics.want(which, move || {
                crate::karaoke::read(SongFile::new(source.as_ref(), item), None)
            });
        }
        self.reading.lyrics.poll();
        let read = self.reading.lyrics.of(which).cloned();
        self.reading.own_waits = !asked && read.is_none();
        let read = read.unwrap_or_default();
        let last = read.lines.iter().map(|l| l.end).max();
        self.reading.own_until = (!read.all).then_some(last.unwrap_or_default());
        let count = 2 * read.lines.len() as u64 + u64::from(read.all);
        let of = (item, "karaoke".to_string(), count, 0, 0);
        if self.reading.of.as_ref() != Some(&of) {
            self.show_page(Page::of_lyrics(&read.lines), of);
        }
        self.reading.lyrics.is_reading().then(|| self.now + LOOK)
    }

    /// The film's own subtitles, as far as they've been read.
    fn read_own(&mut self, item: usize, track: TrackId, asked: bool) -> Option<Instant> {
        let gen = self.details_gen;
        let (id, now) = (track.local_id, self.now);
        // They may be on screen as well. A film can be big, and far away: it's read once.
        let shared = self.subtitles.cues_of(item, id).is_some();
        let mut own = self.reading.own.take();
        own = own.filter(|o| !shared && o.is_of(item, gen, track));
        // A film can be big, and far away. Somebody who asked for its words has them read. A layout alone shows
        // what's been read already: the subtitles on screen, or a read that was going on.
        if !shared && own.is_none() && asked && !self.transcription.passing_by {
            let catalog = self.media_tracks(item)?;
            let found = catalog.subtitles.tracks.iter().find(|t| t.id == track)?;
            let film = self.film_in_memory(item);
            let inside = matches!(catalog.locator(track), Some(TrackLocator::FfStream(_)));
            if inside && film.is_none() && self.is_packed_film(item) {
                return self.video.is_some().then(|| now + LOOK); // until it plays
            }
            own = Some(TrackText::read(
                &self.source,
                item,
                gen,
                catalog,
                found,
                film.as_ref(),
            ));
        }
        let read = match &mut own {
            Some(own) => Some(own.poll()),
            None if shared => self.subtitles.cues_of(item, id),
            None => None,
        };
        let (cues, all) = read.map_or((&[][..], false), |(cues, all)| (cues.cues(), all));
        let until = cues.last().map_or(Duration::ZERO, |c| c.end);
        let count = 2 * cues.len() as u64 + u64::from(all);
        let of = (
            item,
            format!("track {}.{id}", track.catalog_generation),
            count,
            self.video_chapters().len(),
            0,
        );
        // They come in small bits, and a page is made in one go.
        let soon = self.reading.made.is_some_and(|m| now < m + 3 * LOOK);
        let another = self.reading.of.as_ref() != Some(&of);
        let page = (another && (all || !soon || self.reading.page.is_empty()))
            .then(|| Page::of_cues(cues, self.video_chapters()));
        let coming = own.is_some() || shared;
        self.reading.own_waits = !asked && !all && !coming;
        self.reading.own = own;
        self.reading.own_until = (!all).then_some(until);
        if let Some(page) = page {
            self.reading.made = Some(now);
            self.show_page(page, of);
        }
        // Nothing to look for where nothing is being read.
        (!all && coming).then_some(now + LOOK)
    }

    /// Whether the film's own subtitles are being read, or have been, for the transcript.
    #[cfg(test)]
    pub(super) fn reads_own_subtitles(&self) -> bool {
        self.reading.own.is_some()
    }

    fn show_page(&mut self, page: Page, of: (usize, String, u64, usize, u64)) {
        self.reading.page = page;
        self.reading.of = Some(of);
        self.reading.version += 1;
    }

    /// The text, in paragraphs.
    pub fn transcript_page(&self) -> &Page {
        &self.reading.page
    }

    pub(super) fn transcript_panel(&self) -> TranscriptPanel {
        self.tools.built(crate::tools::Tool::Transcript);
        let from = self.displayed_item.map(|i| self.text_from(i));
        let own = matches!(from, Some(TextFrom::Track(_) | TextFrom::Karaoke));
        let length = self.transcript_length();
        let done = if own {
            let until = self.reading.own_until;
            until.unwrap_or_else(|| length.unwrap_or(Duration::MAX))
        } else {
            let done = self.current_transcript().map(|t| t.done().as_slice());
            let done = done.unwrap_or_default().iter();
            done.map(|(from, to)| *to - *from).sum()
        };
        let here = |key: &crate::transcription::store::Key| {
            (Some(key.item), key.deck_gen) == (self.displayed_item, self.details_gen)
        };
        let trouble = self.transcription.unusable.as_ref();
        let trouble = trouble.filter(|u| !own && here(&u.key) && !self.will_fetch(u));
        // One that's only in iCloud is fetched once it plays.
        let away = trouble.is_some_and(|u| u.in_cloud) && self.video.is_none();
        // Nothing can hear it yet: say where to get a model, not "Listening…" for ever.
        let deaf = from == Some(TextFrom::Speech) && !self.transcription_available();
        let state = match trouble {
            _ if deaf => TranscriptState::Failed(self.no_engine_yet().into()),
            _ if away || self.waits_for_play() => {
                TranscriptState::Failed("Play this video to see its transcript".into())
            }
            Some(u) => TranscriptState::Failed(u.why.clone()),
            None if !self.reading.page.is_empty() => TranscriptState::Text,
            None => TranscriptState::Listening,
        };
        TranscriptPanel {
            state,
            version: self.reading.version,
            done,
            length,
            model: self.transcription_models().1.filter(|_| !own),
            own,
            models: self.speakers_status(),
            speakers: self.speakers_heard(),
        }
    }

    /// Nothing can be read of a film in an archive until it plays, except the subtitles beside it.
    fn waits_for_play(&self) -> bool {
        let Some(item) = self.displayed_item.filter(|&i| self.is_packed_film(i)) else {
            return false;
        };
        let inside = match self.text_from(item) {
            TextFrom::NotKnown | TextFrom::Karaoke => false,
            TextFrom::Speech => !self.is_transcribing(),
            TextFrom::Track(t) => {
                let here = self.media_tracks(item).and_then(|c| c.locator(t));
                matches!(here, Some(TrackLocator::FfStream(_)))
            }
        };
        inside && self.reading.page.is_empty() && self.film_in_memory(item).is_none()
    }

    pub(super) fn transcript_length(&self) -> Option<Duration> {
        let song = self.audio_bar().and_then(|a| a.length);
        song.or_else(|| self.displayed_movie()?.duration())
            .or_else(|| self.transcribed_spans().1)
    }

    /// The sentence that's heard now: its paragraph, and from where to where in that, in bytes. None in a karaoke song whose words never change colour, as the disc doesn't say
    /// which one it is.
    pub fn transcript_here(&self) -> Option<(usize, usize, usize)> {
        let (item, heard) = self.heard_now()?;
        let lyrics = self.reading.lyrics.of((self.details_gen, item));
        if self.shows_lyrics() && lyrics.is_some_and(|l| !l.timed) {
            return None;
        }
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
        if let Some(models) = self.speakers_progress() {
            return Some(models);
        }
        let panel = self.transcript_panel();
        if self.transcript_waits_to_be_asked(&panel).is_some() {
            return None; // nothing is on its way
        }
        let length = panel.length.filter(|l| !l.is_zero())?;
        (!panel.all()).then(|| panel.done.as_secs_f64() / length.as_secs_f64())
    }

    /// What the line under the transcript says when the tool came with a layout, and nothing has been read or
    /// heard and nothing is: how to begin (#351). It mustn't say "Listening…" where nothing listens. `None`
    /// whenever somebody asked for the tool, so always in the one tab.
    fn transcript_waits_to_be_asked(&self, panel: &TranscriptPanel) -> Option<String> {
        let failed = matches!(panel.state, TranscriptState::Failed(_));
        if failed || !self.tool_only_laid_out(Tool::Transcript) {
            return None;
        }
        if panel.own && self.shows_lyrics() {
            return self.reading.own_waits.then(|| {
                self.how_to_begin(
                    Action::ShowTranscript,
                    "read the words of this song.",
                    "The words of this song haven't been read.",
                )
            });
        }
        if panel.own {
            return self.reading.own_waits.then(|| {
                self.how_to_begin(
                    Action::ShowTranscript,
                    "read this video's subtitles.",
                    "This video's subtitles haven't been read.",
                )
            });
        }
        let unheard = matches!(panel.state, TranscriptState::Listening) && panel.done.is_zero();
        (unheard && !self.fetches_sound()).then(|| {
            self.how_to_begin(
                Action::ShowTranscript,
                "make a transcript.",
                "No transcript has been made.",
            )
        })
    }

    /// The line under the text: "46:20 of 1:17:52 transcribed".
    pub fn transcript_status(&self) -> String {
        let panel = self.transcript_panel();
        if let (true, TranscriptState::Failed(why)) = (panel.own, &panel.state) {
            return why.clone();
        }
        if let Some(how) = self.transcript_waits_to_be_asked(&panel) {
            return how;
        }
        if panel.own && self.shows_lyrics() {
            let all = self.reading.own_until.is_none();
            return match (&panel.state, all) {
                (TranscriptState::Text, true) => {
                    "Read from the picture, so a few words may be wrong"
                }
                (_, true) => "The words of this song can't be read",
                _ => "Reading the words from the picture…",
            }
            .into();
        }
        if panel.own {
            return match (
                &panel.state,
                panel.all() || self.reading.own_until.is_none(),
            ) {
                (TranscriptState::Text, true) => "From the video's subtitles",
                (_, true) => "These subtitles have no text",
                _ => "Reading the video's subtitles…",
            }
            .into();
        }
        if let (TranscriptState::Text, Some(models)) = (&panel.state, &panel.models) {
            return models.clone();
        }
        if let (TranscriptState::Text, Some(_)) = (&panel.state, panel.speakers) {
            // How far the words are is the line above it.
            return "Telling speakers apart…".into();
        }
        let all = panel.all();
        if let (TranscriptState::Text, true, Some(why)) =
            (&panel.state, all, self.why_no_speakers())
        {
            return why.into();
        }
        match (panel.state, panel.length) {
            (TranscriptState::Failed(why), _) => why,
            // Music alone, or a recording of nothing. "All transcribed" above an empty panel said nothing (JD, 2026-12-31).
            (TranscriptState::Listening, _) if all => "No words were heard".into(),
            _ if all => "All transcribed".into(),
            (TranscriptState::Listening, _) if self.fetches_sound() => {
                "Getting this video from iCloud…".into()
            }
            (TranscriptState::Listening, _) if panel.done.is_zero() => "Listening…".into(),
            (_, Some(length)) => {
                let length = format_video_duration(length); // as in the play controls
                format!("{} of {length} transcribed", clock(panel.done))
            }
            (_, None) => format!("{} transcribed", clock(panel.done)),
        }
    }

    fn shows_lyrics(&self) -> bool {
        self.displayed_item.is_some_and(|i| self.has_lyrics(i))
    }

    /// All of it, with headings and times, to the clipboard. Of a song, only its words.
    pub fn copy_transcript(&mut self) {
        if self.reading.page.is_empty() {
            self.show_toast("Nothing to copy");
            return;
        }
        let name = |voice| self.speaker(voice).name;
        let page = &self.reading.page;
        let (text, what) = match self.shows_lyrics() {
            // Verses, as somebody would write them down.
            true => {
                let verses: Vec<String> = page.paragraphs.iter().map(|p| p.text()).collect();
                (verses.join("\n\n") + "\n", "Copied lyrics")
            }
            false => {
                let text = page.to_text(self.video_chapters(), &name);
                (text, "Copied transcript")
            }
        };
        let toast = Some(what.to_string());
        let text = contract::ClipboardPayload::Text { text, toast };
        self.effects
            .push(contract::CoreEffect::WriteClipboard(text));
    }
}

/// How often to see what a worker has read.
const LOOK: Duration = Duration::from_millis(100);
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
pub(super) mod tests {
    use super::super::audio_play::tests::effects;
    use super::super::transcription::tests::{playing, until, FakeHost};
    use super::*;
    use crate::app_core_impl::test_support::photos_named;
    use crate::transcription::fake::Behaviour;
    #[cfg(target_os = "macos")]
    use std::sync::atomic::Ordering::Relaxed;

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

    /// Two transcripts of one recording had the same version after as many pieces, so the words of the other language
    /// stayed on screen, and were copied.
    #[test]
    fn going_back_to_a_language_shows_its_words() {
        let host = FakeHost::new(Behaviour::Never);
        let (mut core, _on, _) = playing(&host, 0.0);
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        let said = |core: &mut AppCore, language: &str| {
            core.set_transcription_language(Some(language));
            core.tick_transcription();
            core.tick_transcript_tab();
            format!("{:?}", core.reading.page)
        };
        let hears = |core: &mut AppCore, language: &str, word: &str| {
            core.set_transcription_language(Some(language));
            core.transcribe_whole(true);
            let key = core.transcript_key().unwrap().0;
            assert_eq!(key.language, language);
            let word = crate::transcription::Word {
                start: Duration::from_secs(1),
                end: Duration::from_secs(2),
                text: format!(" {word}"),
            };
            let all = Duration::from_secs(600);
            let heard = core.transcription.store.entry(&key);
            heard.add(Duration::ZERO, all, vec![word]);
        };
        hears(&mut core, "en", "hello");
        hears(&mut core, "fr", "bonjour");
        for (language, word) in [("en", "hello"), ("fr", "bonjour"), ("en", "hello")] {
            let page = said(&mut core, language);
            assert!(page.contains(word), "{language}: {page:?}");
        }
    }

    /// The first transcript on a Mac without a speech language: the tab said "Listening…" until something else moved, and
    /// then had no button for the download, since nobody remembered which language was missing.
    #[test]
    fn a_missing_language_is_said_at_once_and_by_name() {
        let host = FakeHost::new(Behaviour::Unusable);
        let (mut core, _on, _) = playing(&host, 0.0);
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        core.tick_transcript_tab();
        effects(&mut core);
        assert!(until(&mut core, |c| c.transcription.unusable.is_some()));
        let tells = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(
            effects(&mut core).iter().any(tells),
            "the tab has to look again"
        );
        assert_eq!(core.transcription_language().as_deref(), Some("en"));
        // Another file's trouble isn't this one's.
        core.displayed_item = Some(1);
        assert_eq!(core.transcription_language(), None);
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

    /// On Windows nobody has a speech model before they've downloaded one. W said "Transcripts aren't available on this
    /// computer" there, and C "Subtitles on", and nothing came (Armin, 2026-12-28).
    #[test]
    fn without_a_model_w_and_c_say_where_to_get_one() {
        let said = |downloads, item: usize, action: Action| {
            let mut host = FakeHost::with_engine(Behaviour::Answers, false);
            Arc::get_mut(&mut host).unwrap().downloads = downloads;
            let (mut core, _on, _) = playing(&host, 0.0);
            core.native_toast = true;
            core.source = photos_named(&["song.flac", "film.mp4", "tune.mod"]);
            core.displayed_item = Some(item);
            let details = crate::app_core::ItemDetails {
                probe_state: ProbeState::Ready,
                media: Some(MediaTrackCatalog::new(
                    1,
                    blaze_decode::MediaBackend::FFmpeg,
                    blaze_decode::TrackSet::complete(vec![]),
                    blaze_decode::TrackSet::complete(vec![]),
                )),
                ..Default::default()
            };
            core.exif_cache.insert(item, details);
            core.dispatch_action(action);
            assert!(!core.transcript_open());
            core.toast_native.take().unwrap().message
        };
        let some = &crate::transcription::catalog::SPEECH_MODELS[..];
        for item in [0, 1] {
            for action in [Action::ShowTranscript, Action::ToggleSubtitles] {
                let said = said(some, item, action);
                assert!(
                    said.contains("Settings ▸ Playback"),
                    "{item} {action:?}: {said}"
                );
            }
        }
        let none = "Transcripts aren't available on this computer";
        assert_eq!(said(&[], 1, Action::ShowTranscript), none);
        assert_eq!(said(&[], 1, Action::ToggleSubtitles), "Subtitles on");
        for downloads in [some, &[]] {
            let said = said(downloads, 2, Action::ShowTranscript);
            assert_eq!(said, "Tracker music has no transcript");
        }
        assert_eq!(
            said(some, 2, Action::ToggleSubtitles),
            "Tracker music has no subtitles"
        );
    }

    /// A folder with a film in it, up on screen with the tab open, and a host with or without an engine.
    pub(in crate::app_core_impl) fn film_folder(
        name: &str,
        engine: bool,
        files: &[(&str, &[u8])],
    ) -> (AppCore, Arc<FakeHost>) {
        let dir =
            std::env::temp_dir().join(format!("blaze-transcript-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in files {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let host = FakeHost::with_engine(Behaviour::Answers, engine);
        let mut core = crate::app_core_impl::test_support::test_core();
        core.native_inspector = true;
        core.source = Arc::new(blaze_source::FsSource::new(vec![dir.join(files[0].0)]));
        core.set_transcriber(Some(host.clone()));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.panels.open_inspector(InspectorTab::Transcript);
        (core, host)
    }

    pub(in crate::app_core_impl) fn read(core: &mut AppCore, done: impl Fn(&AppCore) -> bool) {
        // Apple's reader takes its time on a busy Mac.
        let end = Instant::now() + Duration::from_secs(30);
        while !done(core) {
            assert!(Instant::now() < end, "{:?}", core.transcript_status());
            core.tick();
            core.now = Instant::now();
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    pub(in crate::app_core_impl) const FILM: &[u8] =
        include_bytes!("../../../blaze-decode/tests/fixtures/video/color_with_tone.mp4");
    pub(in crate::app_core_impl) const SAID: &[u8] =
        b"1\n00:00:00,100 --> 00:00:00,900\nI told you the ferry\nwouldn't wait for us.\n\n\
        2\n00:00:01,000 --> 00:00:01,500\nIt's still there.\n";
    const DIT: &[u8] =
        b"1\n00:00:00,100 --> 00:00:00,900\nJe t'avais dit que le bac\nn'attendrait pas.\n";

    /// A film with subtitles and no speech model yet: Transcribe was offered beside them, and then said "Listening…"
    /// for as long as anyone looked (review for 0.11.1).
    #[test]
    fn transcribe_without_a_model_says_why_and_is_offered_only_when_one_can_be_had() {
        let some = &crate::transcription::catalog::SPEECH_MODELS[..];
        for downloads in [some, &[]] {
            let files: &[(&str, &[u8])] = &[("f.mp4", FILM), ("f.en.srt", SAID)];
            let name = format!("no-model-{}", downloads.len());
            let (mut core, _) = film_folder(&name, false, files);
            let mut host = FakeHost::with_engine(Behaviour::Answers, false);
            Arc::get_mut(&mut host).unwrap().downloads = downloads;
            core.set_transcriber(Some(host));
            read(&mut core, |c| {
                c.transcript_status() == "From the video's subtitles"
            });
            assert_eq!(core.transcript_offers_speech(), !downloads.is_empty());
            core.choose_transcript(TextFrom::Speech);
            for _ in 0..5 {
                core.tick();
            }
            let status = core.transcript_status();
            assert!(
                matches!(core.transcript_panel().state, TranscriptState::Failed(_)),
                "{status}"
            );
            match downloads.is_empty() {
                false => assert!(status.contains("Settings ▸ Playback"), "{status}"),
                true => assert_eq!(status, "Transcripts aren't available on this computer"),
            }
        }
    }

    #[test]
    fn a_film_with_subtitles_beside_it_needs_no_engine() {
        for engine in [true, false] {
            let files: &[(&str, &[u8])] = &[("f.mp4", FILM), ("f.fr.srt", DIT), ("f.en.srt", SAID)];
            let (mut core, host) = film_folder(&format!("beside-{engine}"), engine, files);
            read(&mut core, |c| {
                c.transcript_status() == "From the video's subtitles"
            });
            let text = core.transcript_page().paragraphs[0].text();
            let tracks = core.transcript_tracks();
            assert_eq!(tracks.len(), 2, "{tracks:?}");
            let shown = |core: &AppCore| core.transcript_tracks().iter().position(|t| t.2);
            // The language that's spoken isn't known here, so it's what the subtitles would show.
            let first = shown(&core).unwrap();
            assert!(
                text.contains(if tracks[first].1.contains("English") {
                    "ferry"
                } else {
                    "bac"
                }),
                "{text}"
            );
            assert!(host.sounds_held() == 0 && core.transcript_progress().is_none());
            // Another one, by hand.
            core.choose_transcript(TextFrom::Track(tracks[1 - first].0));
            read(&mut core, |c| {
                c.transcript_page()
                    .paragraphs
                    .first()
                    .is_some_and(|p| p.text() != text)
            });
            assert_eq!(shown(&core), Some(1 - first));
            // Or the engine, where there is one.
            core.choose_transcript(TextFrom::Speech);
            core.tick();
            assert_eq!(shown(&core), None);
            if engine {
                read(&mut core, |c| {
                    c.current_transcript().is_some_and(|t| t.version() > 0)
                });
                assert_eq!(host.sounds_held(), 1);
            }
        }
    }

    #[test]
    fn a_film_without_subtitles_is_heard_or_has_no_tab() {
        let files: &[(&str, &[u8])] = &[("f.mp4", FILM)];
        let (mut core, _) = film_folder("without", true, files);
        read(&mut core, |c| !c.transcript_page().is_empty());
        assert!(core.current_transcript().is_some());
        let (mut core, _) = film_folder("nothing", false, files);
        read(&mut core, |c| {
            c.exif_cache
                .get(&0)
                .is_some_and(|d| d.probe_state == ProbeState::Ready)
        });
        assert_eq!(core.inspector_tab(), InspectorTab::Details);
        assert!(!core.inspector_tabs().contains(&InspectorTab::Transcript));
    }

    /// An MP4's tracks come from AVFoundation on the Mac, which plays its subtitles but doesn't hand over their text.
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    #[test]
    fn an_mp4_with_subtitles_inside_is_read_too() {
        const FILM: &[u8] =
            include_bytes!("../../../blaze-decode/tests/fixtures/video/multitrack.mp4");
        let (mut core, host) = film_folder("inside-mp4", true, &[("f.mp4", FILM)]);
        read(&mut core, |c| {
            c.transcript_status() == "From the video's subtitles"
        });
        assert!(!core.transcript_page().is_empty() && host.sounds_held() == 0);
        let tracks = core.transcript_tracks();
        assert!(
            !tracks.is_empty() && tracks.iter().filter(|t| t.2).count() == 1,
            "{tracks:?}"
        );
    }

    /// Text inside the film itself, without the pictures and the signs.
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    #[test]
    fn a_film_with_subtitles_inside_is_read() {
        const FILM: &[u8] =
            include_bytes!("../../../blaze-decode/tests/fixtures/video/multitrack.mkv");
        let (mut core, host) = film_folder("inside", true, &[("f.mkv", FILM)]);
        read(&mut core, |c| {
            c.transcript_status() == "From the video's subtitles"
        });
        assert!(!core.transcript_page().is_empty() && host.sounds_held() == 0);
        assert!(core
            .transcript_tracks()
            .iter()
            .all(|t| !t.1.contains("PGS")));
    }

    /// A film out of an archive, up on screen with the tab open and its tracks known. It isn't playing.
    fn film_in_an_archive(film: &'static [u8], name: &'static str) -> (AppCore, Arc<FakeHost>) {
        struct Packed(&'static [u8], &'static str);
        impl blaze_source::ItemSource for Packed {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                self.1
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                Ok(self.0.to_vec())
            }
        }
        let (mut core, host) = film_folder(&format!("packed-{name}"), true, &[("f.mp4", FILM)]);
        core.source = Arc::new(Packed(film, name));
        #[cfg(feature = "ffprobe")]
        let media = blaze_decode::ff_probe_tracks(&in_memory(film, name), 1).ok();
        #[cfg(not(feature = "ffprobe"))]
        let media = None;
        let details = crate::app_core::ItemDetails {
            probe_state: ProbeState::Ready,
            media,
            ..Default::default()
        };
        core.exif_cache.insert(0, details);
        (core, host)
    }

    fn in_memory(film: &[u8], name: &str) -> VideoInput {
        VideoInput::Bytes {
            data: Arc::new(film.to_vec()),
            name: name.into(),
        }
    }

    /// Play it: by Blaze itself, or by the system's player, which gets the same bytes.
    fn play(core: &mut AppCore, input: &VideoInput, native: bool) {
        let id = crate::video::VideoSessionId(7);
        core.video = Some(if native {
            let mut proxy = crate::video_native::NativeVideoProxy::new(0, id, true);
            proxy.media = Some(input.clone());
            proxy.set_position(Duration::ZERO);
            ActiveVideoBackend::Native(proxy)
        } else {
            let (session, _) = crate::video_session::VideoSession::new(id, 4);
            let film = crate::video_session::ActiveVideo::new(session, 0);
            film.media.set(input.clone()).unwrap();
            ActiveVideoBackend::Session(film)
        });
    }

    fn shares(a: &Option<VideoInput>, b: &VideoInput) -> bool {
        matches!((a, b), (Some(VideoInput::Bytes { data: a, .. }), VideoInput::Bytes { data: b, .. })
            if Arc::ptr_eq(a, b))
    }

    const PLAY_IT: &str = "Play this video to see its transcript";

    /// It's gigabytes, so it's never unpacked for this. What plays is in memory anyway.
    #[test]
    fn a_film_in_an_archive_is_heard_from_what_plays() {
        for native in [false, true] {
            let (mut core, host) = film_in_an_archive(FILM, "f.mp4");
            for _ in 0..5 {
                core.tick_transcript_tab();
                core.tick_transcription();
            }
            assert_eq!(core.transcript_status(), PLAY_IT);
            assert!(host.inputs().is_empty(), "nothing to hear yet");
            let film = in_memory(FILM, "f.mp4");
            play(&mut core, &film, native);
            assert!(until(&mut core, |c| c
                .current_transcript()
                .is_some_and(|t| t.version() > 0)));
            assert!(shares(&host.inputs()[0], &film), "one copy");
            core.tick_transcript_tab();
            assert_ne!(core.transcript_status(), PLAY_IT);
            // It has ended: the text stays, and the rest is still heard.
            core.video = None;
            core.tick_transcript_tab();
            core.tick_transcription();
            assert!(!core.transcript_page().is_empty());
            assert_eq!((host.sounds_held(), host.inputs().len()), (1, 1));
            // Played again, it has been unpacked again: not two copies at once.
            let again = in_memory(FILM, "f.mp4");
            play(&mut core, &again, native);
            assert!(until(&mut core, |_| host.inputs().len() == 2));
            assert!(shares(&host.inputs()[1], &again));
            assert!(until(&mut core, |_| host.sounds_held() == 1));
        }
    }

    /// Its picture, its tracks and its player all want the whole film within a moment. Each used to unpack it.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn nobody_makes_a_copy_of_a_film_in_an_archive() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        #[derive(Default)]
        struct Packed {
            film: Arc<Vec<u8>>,
            copies: AtomicUsize,
            shared: AtomicUsize,
        }
        impl blaze_source::ItemSource for Packed {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "f.mp4"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                self.copies.fetch_add(1, Ordering::SeqCst);
                Ok(self.film.to_vec())
            }
            fn shared_bytes(&self, _: usize) -> std::io::Result<Arc<Vec<u8>>> {
                self.shared.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::clone(&self.film))
            }
        }
        let source = Arc::new(Packed {
            film: Arc::new(FILM.to_vec()),
            ..Default::default()
        });
        let seen = |what: &str, readers: usize| {
            assert_eq!(source.copies.load(Ordering::SeqCst), 0, "{what}");
            let shared = source.shared.swap(0, Ordering::SeqCst);
            assert!(shared >= readers, "{what}: {shared}");
        };
        crate::media_details::probe_job(source.as_ref(), 0, 1);
        seen(
            "its tracks",
            usize::from(cfg!(any(windows, feature = "ffvideo"))),
        );
        let go = AtomicBool::new(false);
        let _ = crate::engine::decode_item_cancellable(source.as_ref(), 0, None, false, &go);
        seen(
            "its picture",
            usize::from(cfg!(any(windows, feature = "ffvideo"))),
        );
        crate::frame_capture::video_input(source.as_ref(), 0).unwrap();
        seen("a frame of it", 1);

        let mut core = crate::app_core_impl::test_support::test_core();
        core.source = source.clone();
        core.displayed_item = Some(0);
        core.start_video_session(0);
        let end = Instant::now() + Duration::from_secs(20);
        while core.film_in_memory(0).is_none() {
            assert!(Instant::now() < end, "it never came");
            #[cfg(target_os = "macos")]
            core.drain_archive_video_read();
            std::thread::sleep(Duration::from_millis(1));
        }
        let Some(VideoInput::Bytes { data, .. }) = core.film_in_memory(0) else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&data, &source.film));
        seen("its player", 1);
    }

    /// Nobody can look into its file, and it has no subtitles. It's heard in the tab without being played, and
    /// while it plays there's the Transcribed row, with C or by itself.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_video_from_apple_photos_is_transcribed() {
        use crate::app_core_impl::library_view::tests::{films, opened};
        let mut r = opened();
        let host = FakeHost::new(Behaviour::Answers);
        r.core.native_inspector = true;
        r.core.set_transcriber(Some(host.clone()));
        r.jump("c");
        r.pass(100);
        assert!(r.core.inspector_tabs().contains(&InspectorTab::Transcript));
        assert!(!r.core.is_packed_film(r.core.displayed_item.unwrap()));
        r.core.panels.open_inspector(InspectorTab::Transcript);
        read(&mut r.core, |c| !c.transcript_page().is_empty());
        assert!(matches!(host.inputs()[..], [None]));
        // Closed again and played, with subtitles off and on.
        r.core.panels.toggle_inspector(InspectorTab::Transcript);
        films(&mut r);
        r.core.toggle_play_pause();
        let id = films(&mut r)[0].2;
        r.core.native_video_opened(id, 75_000, true);
        r.core.native_video_state_changed(id, 2);
        let item = r.core.displayed_item.unwrap();
        read(&mut r.core, |c| c.subtitle_tracks_known());
        let rows = r.core.subtitle_picker_rows();
        assert!(rows.last().unwrap().label.starts_with("Transcribed"));
        assert!(!r.core.transcription_shown(item));
        r.core.select_subtitle_row(rows.len() - 1);
        assert!(r.core.transcription_shown(item) && r.core.subtitles_on());
        r.core.transcription.showing = false;
        assert!(!r.core.transcription_shown(item));
        r.core.settings.automatic_transcription = true;
        assert!(r.core.transcription_shown(item));
    }

    /// One that can't be heard says so to someone who asked, and not to someone who only has it on for everything.
    #[cfg(target_os = "macos")]
    #[test]
    fn what_cant_be_heard_is_said_when_somebody_asked() {
        use crate::app_core_impl::library_view::tests::{films, opened};
        for asked in [false, true] {
            let mut r = opened();
            let host = FakeHost::new(Behaviour::Answers);
            host.no_sound.store(true, Relaxed);
            r.core.native_toast = true;
            r.core.set_transcriber(Some(host.clone()));
            r.core.settings.automatic_transcription = true;
            r.core.subtitles.selection.enabled = true;
            r.jump("c");
            r.pass(100);
            films(&mut r);
            r.core.toggle_play_pause();
            let id = films(&mut r)[0].2;
            r.core.native_video_opened(id, 75_000, true);
            r.core.native_video_state_changed(id, 2);
            r.core.native_video_progress(id, 1.0, 75.0);
            r.core.transcription.showing = asked;
            r.core.toast_native = None;
            read(&mut r.core, |c| c.transcription.unusable.is_some());
            let said = asked.then_some("Can't transcribe: This video has no sound");
            assert_eq!(r.said(), said);
            assert_eq!(host.inputs().len(), 1, "it isn't tried again and again");
        }
    }

    #[cfg(target_os = "macos")]
    fn a_video_in_icloud() -> (
        crate::app_core_impl::library_view::tests::Rig,
        Arc<FakeHost>,
    ) {
        let mut r = crate::app_core_impl::library_view::tests::opened();
        let host = FakeHost::new(Behaviour::Answers);
        host.in_cloud.store(true, Relaxed);
        r.core.native_inspector = true;
        r.core.native_toast = true;
        r.core.set_transcriber(Some(host.clone()));
        r.jump("c");
        r.pass(100);
        r.core.toast_native = None;
        (r, host)
    }

    #[cfg(target_os = "macos")]
    fn play_it(r: &mut crate::app_core_impl::library_view::tests::Rig) {
        use crate::app_core_impl::library_view::tests::films;
        films(r);
        r.core.toggle_play_pause();
        let id = films(r)[0].2;
        r.core.native_video_opened(id, 75_000, true);
        r.core.native_video_state_changed(id, 2);
        r.core.native_video_progress(id, 1.0, 75.0);
    }

    /// Looking through the library fetches no videos. Playing one does, and says so, and leaving it calls that off.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_video_in_icloud_is_fetched_once_it_plays() {
        let (mut r, host) = a_video_in_icloud();
        host.on_its_way.store(true, Relaxed);
        r.core.panels.open_inspector(InspectorTab::Transcript);
        read(&mut r.core, |c| c.transcript_status() == PLAY_IT);
        r.core.tick_transcription();
        assert_eq!(host.inputs().len(), 1, "it isn't tried again and again");
        play_it(&mut r);
        let coming = "Getting this video from iCloud…";
        assert_eq!(r.core.transcript_status(), coming, "from the first moment");
        read(&mut r.core, |c| {
            assert_eq!(c.transcript_status(), coming);
            host.inputs().len() == 2
        });
        // Leaving calls it off.
        r.jump("a");
        r.core.tick_transcription();
        read(&mut r.core, |_| host.called_off.load(Relaxed) == 1);
        // Back again, it comes.
        r.jump("c");
        r.pass(100);
        host.on_its_way.store(false, Relaxed);
        play_it(&mut r);
        read(&mut r.core, |c| !c.transcript_page().is_empty());
        assert!(r.core.transcript_status().contains("transcribed"));
        assert_eq!(r.said(), None);
    }

    /// The network goes away for a while. There's no gap in the words after that.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_piece_that_didnt_come_is_asked_for_again() {
        let (mut r, host) = a_video_in_icloud();
        host.lost.store(2, Relaxed);
        r.core.panels.open_inspector(InspectorTab::Transcript);
        play_it(&mut r);
        let mut waited = Duration::ZERO;
        let end = Instant::now() + Duration::from_secs(20);
        while r.core.transcript_page().is_empty() {
            assert!(Instant::now() < end, "{}", r.core.transcript_status());
            let next = r.core.tick_transcription();
            r.core.tick_transcript_tab();
            if let Some(rest) = next.map(|t| t - r.core.now).filter(|t| t.as_secs() > 1) {
                assert!(!r.core.transcript_status().contains("All"));
                waited += rest;
                r.core.now += rest;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(waited.as_secs(), 20, "twice, and not at once");
        let first = &r.core.transcript_page().paragraphs[0];
        assert!(
            first.start() < Duration::from_secs(1),
            "{:?}",
            first.start()
        );
    }

    /// Nobody asked about this video with Automatic transcription. So it's as careful as with photos.
    #[cfg(target_os = "macos")]
    #[test]
    fn automatic_transcription_fetches_sparingly() {
        for (sparing, slides, asked, fetched) in [
            (false, false, false, true),
            (true, false, false, false),
            (false, true, false, false),
            (true, false, true, true),
            (false, true, true, true),
        ] {
            let (mut r, _host) = a_video_in_icloud();
            r.core.settings.automatic_transcription = true;
            r.core.subtitles.selection.enabled = true;
            r.fake.full.store(sparing, Relaxed);
            play_it(&mut r);
            r.core.slides.by_itself = slides;
            r.core.transcription.showing = asked;
            let done = |c: &AppCore| c.current_transcript().is_some_and(|t| t.version() > 0);
            read(&mut r.core, |c| {
                done(c) || c.transcription.unusable.is_some()
            });
            let what = format!("{sparing} {slides} {asked}");
            assert_eq!(done(&r.core), fetched, "{what}");
            // The library has its own word about a full disk.
            let said = r.said().unwrap_or_default();
            assert!(!said.contains("transcribe"), "{what}: {said}");
        }
    }

    /// A film in a folder is opened on its own, whatever plays.
    #[test]
    fn a_film_in_a_folder_needs_nothing_from_the_player() {
        let (mut core, host) = film_folder("on-its-own", true, &[("f.mp4", FILM)]);
        read(&mut core, |c| !c.transcript_page().is_empty());
        assert!(host.inputs().iter().all(Option::is_none));
    }

    /// Its own subtitles are read from what plays too, in the tab and on screen.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn subtitles_inside_a_film_in_an_archive_are_read_from_what_plays() {
        const FILM: &[u8] =
            include_bytes!("../../../blaze-decode/tests/fixtures/video/multitrack.mkv");
        let (mut core, host) = film_in_an_archive(FILM, "f.mkv");
        // What another film said is still there.
        let word = crate::transcription::Word {
            text: "Hello".into(),
            start: Duration::ZERO,
            end: Duration::from_secs(1),
        };
        let mut done = crate::transcription::plan::Spans::default();
        done.add(Duration::ZERO, Duration::from_secs(1));
        core.reading.page = Page::of_talk(&[word], &done, &[], &[]);
        core.reading.of = Some((7, String::new(), 1, 0, 0));
        assert!(!core.transcript_page().is_empty());
        core.tick_transcript_tab();
        assert!(core.transcript_page().is_empty());
        assert_eq!(core.transcript_status(), PLAY_IT);
        play(&mut core, &in_memory(FILM, "f.mkv"), false);
        let end = Instant::now() + Duration::from_secs(30);
        while core.transcript_status() != "From the video's subtitles" {
            assert!(Instant::now() < end, "{}", core.transcript_status());
            core.now = Instant::now();
            core.tick_transcript_tab();
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(!core.transcript_page().is_empty() && host.inputs().is_empty());
        core.video = None;
        core.tick_transcript_tab();
        assert!(!core.transcript_page().is_empty(), "it stays");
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
        let page = core.transcript_page().to_text(&[], &|_| unreachable!());
        assert!(page.contains(&text), "{:?}", core.transcript_panel());
        // It's let go of when it's closed.
        let version = core.transcript_panel().version;
        core.panels.inspector = None;
        core.tick();
        assert!(core.transcript_page().is_empty() && core.transcript_panel().version != version);
    }
}
