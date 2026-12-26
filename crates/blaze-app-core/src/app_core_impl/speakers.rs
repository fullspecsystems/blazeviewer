//! **"Speaker 1", "Speaker 2" in the Transcript tab** (task #307): the switch, the models it needs, the job that
//! listens, and the names people give them. How speakers are told apart is [`crate::speakers`].
//!
//! It listens to the whole recording once, beside the engine that recognizes the words, and only while the tab is open.
//! It's much quicker than that engine, so the numbers are right from early on and stay the same. They, and the names,
//! are forgotten with the transcripts when the folder is left.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::transcription::{SoundAccess, Transcriber};
use super::*;
use crate::model_files::{Fetch, ModelSet};
use crate::speakers::{Plda, Turn, VoiceNetworks};

/// What a host needs to tell speakers apart.
pub type SpeakerEngine = (Box<dyn VoiceNetworks>, Plda);

/// How often it's looked at while something is going on.
const LOOK: Duration = Duration::from_millis(200);
/// How long the tab says why the models didn't come.
const SAID: Duration = Duration::from_secs(12);
/// Longer names don't fit the panel.
const LONGEST_NAME: usize = 40;

/// What the tab's menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpeakersOffer {
    /// Nothing: this computer can't, or the text isn't from an engine.
    No,
    /// To download the models first: so many bytes.
    Missing(u64),
    /// They're on their way, from 0 to 1.
    Fetching(f64),
    Off,
    On,
}

/// Somebody who speaks, as the tab shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub voice: usize,
    /// Which of the shell's colors. Two voices with the same name have the same.
    pub color: usize,
    pub name: String,
    /// Somebody gave it that name. Without one, the shell shows that a click does.
    pub named: bool,
}

struct Job {
    item: usize,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Vec<Turn>, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct Speakers {
    job: Option<Job>,
    fetch: Option<Fetch>,
    /// Whether the models are on the disk. `None`: nobody has looked since the tab was opened.
    here: Option<bool>,
    /// Why the download failed, and until when that's said.
    trouble: Option<(String, Instant)>,
    /// Who speaks when, by item. Without turns there's only one voice.
    heard: HashMap<usize, Vec<Turn>>,
    failed: HashSet<usize>,
    /// By item and voice.
    names: HashMap<(usize, usize), String>,
    /// Another number with every change of what the text shows.
    version: u64,
}

impl Speakers {
    /// Another folder: its recordings are others.
    pub(super) fn forget(&mut self) {
        self.job = None;
        self.heard.clear();
        self.failed.clear();
        self.names.clear();
        self.version += 1;
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }
}

impl AppCore {
    /// The models, and the folder that they go to.
    fn speaker_models(&self) -> Option<(&'static ModelSet, PathBuf)> {
        let host = self.transcription.host.as_ref()?;
        Some((host.speaker_models()?, host.models_dir()?))
    }

    pub fn speakers_offer(&self) -> SpeakersOffer {
        let speakers = &self.transcription.speakers;
        let Some((set, dir)) = self.speaker_models().filter(|_| self.wants_speech()) else {
            return SpeakersOffer::No;
        };
        if let Some(fetch) = &speakers.fetch {
            return SpeakersOffer::Fetching(fetch.progress());
        }
        match speakers.here.unwrap_or_else(|| set.is_here(&dir)) {
            false => SpeakersOffer::Missing(set.size()),
            true if self.settings.tell_speakers_apart => SpeakersOffer::On,
            true => SpeakersOffer::Off,
        }
    }

    /// The switch in the tab's menu. Without the models it gets them, and while they come it calls that off.
    pub fn toggle_speakers(&mut self) {
        let on = match self.speakers_offer() {
            SpeakersOffer::No => return,
            SpeakersOffer::Missing(_) => {
                let Some((set, dir)) = self.speaker_models() else {
                    return;
                };
                self.transcription.speakers.trouble = None;
                self.transcription.speakers.fetch = Some(Fetch::start(set, dir, self.now));
                true
            }
            SpeakersOffer::Off => true,
            SpeakersOffer::On | SpeakersOffer::Fetching(_) => false,
        };
        let speakers = &mut self.transcription.speakers;
        if !on {
            (speakers.fetch, speakers.job) = (None, None);
        }
        speakers.failed.clear();
        speakers.version += 1;
        self.settings.tell_speakers_apart = on;
        if self.persist_prefs {
            self.settings.save();
        }
    }

    /// The line about the models, while they come or when they didn't.
    pub(super) fn speakers_status(&self) -> Option<String> {
        let speakers = &self.transcription.speakers;
        match &speakers.fetch {
            Some(fetch) => {
                let percent = (fetch.progress() * 100.0) as u32;
                Some(format!("Downloading from Hugging Face… {percent}%"))
            }
            None => {
                let trouble = speakers.trouble.as_ref();
                let trouble = trouble.filter(|(_, until)| self.now < *until);
                trouble.map(|(why, _)| why.clone())
            }
        }
    }

    pub(super) fn speakers_progress(&self) -> Option<f64> {
        let fetch = self.transcription.speakers.fetch.as_ref();
        fetch.map(Fetch::progress)
    }

    /// Who speaks when in this item, if that's to be shown.
    pub(super) fn speaker_turns(&self, item: usize) -> &[Turn] {
        let heard = self.transcription.speakers.heard.get(&item);
        let heard = heard.filter(|_| self.settings.tell_speakers_apart);
        heard.map_or(&[], Vec::as_slice)
    }

    /// Somebody who speaks in the recording on screen.
    pub(super) fn speaker(&self, voice: usize) -> Speaker {
        let names = &self.transcription.speakers.names;
        let item = self.displayed_item.unwrap_or(usize::MAX);
        let name = names.get(&(item, voice));
        // One person whose voice was taken for two gets the same name twice, and then it's one color.
        let same = |v: &usize| name.is_some() && names.get(&(item, *v)) == name;
        Speaker {
            voice,
            color: (0..voice).find(same).unwrap_or(voice),
            named: name.is_some(),
            name: name.map_or_else(|| format!("Speaker {}", voice + 1), String::clone),
        }
    }

    /// For each paragraph of the text who speaks, if they are told apart.
    pub fn transcript_speakers(&self) -> Vec<Option<Speaker>> {
        let paragraphs = self.transcript_page().paragraphs.iter();
        paragraphs
            .map(|p| p.voice.map(|v| self.speaker(v)))
            .collect()
    }

    /// Give a speaker a name, everywhere in this recording. Without one it's the number again.
    pub fn name_speaker(&mut self, voice: usize, name: &str) {
        let Some(item) = self.displayed_item else {
            return;
        };
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name: String = name.chars().take(LONGEST_NAME).collect();
        let speakers = &mut self.transcription.speakers;
        if name.is_empty() || name == format!("Speaker {}", voice + 1) {
            speakers.names.remove(&(item, voice));
        } else {
            speakers.names.insert((item, voice), name);
        }
        speakers.version += 1;
    }

    /// Get the models, and listen to the recording whose transcript is open. Returns when to look again.
    pub(super) fn tick_speakers(&mut self) -> Option<Instant> {
        let before = self.transcription.speakers.version;
        let next = self.look_after_speakers();
        // The text is made anew with the next tick.
        let news = self.transcription.speakers.version != before;
        news.then_some(self.now).or(next)
    }

    fn look_after_speakers(&mut self) -> Option<Instant> {
        let now = self.now;
        let open = self.transcript_open();
        let models = self.speaker_models().filter(|_| open);
        let speakers = &mut self.transcription.speakers;
        if let Some(result) = speakers.fetch.as_mut().and_then(|f| f.poll(now)) {
            (speakers.fetch, speakers.here) = (None, None);
            speakers.version += 1;
            speakers.trouble = result.err().map(|why| (why, now + SAID));
        }
        // The line about the transcript is back after that.
        let said = speakers.trouble.as_ref().map(|t| t.1);
        if said.is_some_and(|until| now >= until) {
            speakers.trouble = None;
            speakers.version += 1;
        }
        match &models {
            None => speakers.here = None,
            Some((set, dir)) if speakers.here.is_none() => speakers.here = Some(set.is_here(dir)),
            Some(_) => {}
        }
        let said = speakers.trouble.as_ref().map(|t| t.1);
        let fetching = speakers.fetch.is_some().then(|| now + LOOK).or(said);
        let item = self.transcription.heard_whole();
        let item = item.filter(|_| open && self.settings.tell_speakers_apart);
        let speakers = &mut self.transcription.speakers;
        if speakers.job.as_ref().map(|j| j.item) != item {
            speakers.job = None;
        }
        let Some(item) = item.filter(|i| !speakers.heard.contains_key(i)) else {
            return fetching;
        };
        if speakers.here != Some(true) || speakers.failed.contains(&item) {
            return fetching;
        }
        if speakers.job.is_none() {
            let (host, (set, dir)) = (self.transcription.host.clone()?, models?);
            let film = self.film_in_memory(item);
            let fetch = self.fetches_from_icloud();
            let job = start(
                host,
                set.dir(&dir),
                Arc::clone(&self.source),
                item,
                film,
                fetch,
            );
            self.transcription.speakers.job = Some(job);
        }
        let speakers = &mut self.transcription.speakers;
        let answer = match speakers.job.as_ref()?.result.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return Some(now + LOOK),
            Err(TryRecvError::Disconnected) => Err("it stopped".into()),
        };
        speakers.job = None;
        match answer {
            Ok(turns) => {
                speakers.heard.insert(item, turns);
                speakers.version += 1;
            }
            // The text is there all the same. Leaving the file and coming back tries it again.
            Err(why) => {
                eprintln!("speakers: they can't be told apart: {why}");
                speakers.failed.insert(item);
            }
        }
        fetching
    }
}

fn start(
    host: Arc<dyn Transcriber>,
    models: PathBuf,
    source: Arc<dyn ItemSource>,
    item: usize,
    playing: Option<crate::video::VideoInput>,
    fetch: bool,
) -> Job {
    let (send, result) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let listen = move || -> Result<Vec<Turn>, String> {
        let how = SoundAccess {
            playing,
            fetch,
            fetching: &|| (),
            stop: &stopped,
        };
        let mut sound = host.sound(&source, item, how).map_err(|e| e.to_string())?;
        let (mut networks, plda) = host.speaker_engine(Path::new(&models))?;
        crate::speakers::listen(&mut *sound, &mut *networks, &plda, &stopped)
    };
    let spawned = std::thread::Builder::new()
        .name("blaze-speakers".into())
        .spawn(move || {
            let _ = send.send(listen());
        });
    if let Err(e) = spawned {
        eprintln!("speakers: no thread for them: {e}");
    }
    Job { item, stop, result }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::effects;
    use super::super::transcription::tests::{playing, until, FakeHost};
    use super::*;
    use crate::model_files::tests::{models, server, set, Does};
    use crate::transcription::fake::Behaviour;

    /// Two people, with a word every half second.
    const TALK: &[(Option<usize>, u64)] = &[
        (Some(4), 20),
        (Some(1), 6),
        (Some(4), 10),
        (Some(1), 90),
        (Some(4), 30),
    ];

    struct Rig {
        core: AppCore,
        host: Arc<FakeHost>,
        dir: PathBuf,
        _on: crate::audio::Forced,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A recording whose transcript is open. The models come from a server that `does` so.
    fn open(name: &str, talk: &[(Option<usize>, u64)], does: Does) -> Rig {
        let long: u64 = talk.iter().map(|t| t.1).sum();
        let mut host = FakeHost::sized(Behaviour::Answers, Duration::from_secs(long));
        let dir = models(name);
        let files = set(server(does).0, &["a.net/big.bin", "b.json"]);
        let own = Arc::get_mut(&mut host).unwrap();
        own.speakers = Some((files, dir.clone()));
        own.talk = talk.to_vec();
        let (mut core, on, id) = playing(&host, 1.0);
        core.audio_track_duration(id.0, Some(Duration::from_secs(long)));
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        Rig {
            core,
            host,
            dir,
            _on: on,
        }
    }

    fn look(rig: &mut Rig, what: &str, done: impl Fn(&AppCore) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(&rig.core) {
            assert!(
                Instant::now() < end,
                "{what}: {}",
                rig.core.transcript_status()
            );
            rig.core.now = Instant::now();
            rig.core.tick_transcription();
            rig.core.tick_transcript_tab();
            rig.core.tick_speakers();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn named(core: &AppCore) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for s in core.transcript_speakers() {
            let name = s.map_or("-".into(), |s| format!("{} {}", s.name, s.color));
            if names.last() != Some(&name) {
                names.push(name);
            }
        }
        names
    }

    fn all(core: &AppCore) -> bool {
        core.transcript_panel().all() && core.transcription.speakers.job.is_none()
    }

    #[test]
    fn the_first_time_it_gets_the_models_and_then_the_names_appear() {
        let mut rig = open("first", TALK, Does::Well);
        look(&mut rig, "the words", |c| !c.transcript_page().is_empty());
        let size = rig.host.speakers.as_ref().unwrap().0.size();
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::Missing(size));
        assert_eq!(named(&rig.core), ["-"]);
        assert!(!rig.dir.exists(), "nobody asked");
        rig.core.toggle_speakers();
        assert!(matches!(
            rig.core.speakers_offer(),
            SpeakersOffer::Fetching(_)
        ));
        assert!(rig
            .core
            .transcript_status()
            .starts_with("Downloading from Hugging Face… "));
        assert!(rig.core.transcript_progress().is_some());
        look(&mut rig, "the names", |c| {
            c.transcript_speakers()[0].is_some()
        });
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::On);
        look(&mut rig, "all of it", all);
        let turns = [
            "Speaker 1 0",
            "Speaker 2 1",
            "Speaker 1 0",
            "Speaker 2 1",
            "Speaker 1 0",
        ];
        assert_eq!(named(&rig.core), turns);
        assert_eq!(rig.core.transcript_status(), "All transcribed");
        // It has listened once, and won't again.
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
        rig.core.toggle_speakers();
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::Off);
        look(&mut rig, "no names", |c| named(c) == ["-"]);
        rig.core.toggle_speakers();
        look(&mut rig, "names again", |c| named(c) == turns);
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
    }

    fn with_models(name: &str, talk: &[(Option<usize>, u64)]) -> Rig {
        let mut rig = open(name, talk, Does::Well);
        rig.core.toggle_speakers(); // nothing to tell apart yet, but it gets them
        look(&mut rig, "the words", |c| !c.transcript_page().is_empty());
        if !rig.core.settings.tell_speakers_apart {
            rig.core.toggle_speakers();
        }
        look(&mut rig, "all of it", all);
        let listened = |c: &AppCore| !c.transcription.speakers.heard.is_empty();
        look(&mut rig, "who speaks", listened);
        look(&mut rig, "the page", |_| true);
        rig.core.tick_transcript_tab();
        rig
    }

    /// Nothing else happens while somebody waits for the names, and the app sleeps until it's asked to look. So this only
    /// looks when the speakers themselves have asked.
    #[test]
    fn the_names_appear_without_touching_anything() {
        let mut rig = open("asleep", TALK, Does::Well);
        look(&mut rig, "all of it", all);
        rig.core.now = Instant::now();
        assert_eq!(rig.core.tick_speakers(), None, "nothing to wait for");
        rig.core.toggle_speakers();
        let (mut lines, mut wake) = (Vec::new(), Some(rig.core.now));
        loop {
            let at = wake.expect("it went to sleep for good");
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            rig.core.now = Instant::now();
            // As in the core's own tick: the panel is looked at before anything new comes.
            let panel = rig.core.transcript_panel().models;
            if lines.last() != Some(&panel) {
                lines.push(panel);
            }
            if rig.core.transcript_speakers().iter().any(Option::is_some) {
                break;
            }
            rig.core.tick_transcription();
            let tab = rig.core.tick_transcript_tab();
            let speakers = rig.core.tick_speakers();
            wake = tab.into_iter().chain(speakers).min();
        }
        assert!(
            lines[0].as_ref().unwrap().starts_with("Downloading"),
            "{lines:?}"
        );
        assert_eq!(lines.last(), Some(&None));
    }

    #[test]
    fn people_get_names() {
        let mut rig = with_models("names", TALK);
        let page = rig.core.transcript_panel().version;
        rig.core.name_speaker(1, "  Ada \n Lovelace ");
        rig.core.tick_transcript_tab();
        assert_ne!(
            rig.core.transcript_panel().version,
            page,
            "the shell has to look"
        );
        assert_eq!(named(&rig.core)[..2], ["Speaker 1 0", "Ada Lovelace 1"]);
        effects(&mut rig.core);
        rig.core.copy_transcript();
        let copied = effects(&mut rig.core).into_iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text),
            _ => None,
        });
        let copied = copied.unwrap();
        assert!(copied.starts_with("Speaker 1, 0:00\nw0 w500"), "{copied}");
        assert!(copied.contains("\nAda Lovelace, 0:20\n"), "{copied}");
        // One person who was taken for two.
        rig.core.name_speaker(0, "Ada Lovelace");
        assert_eq!(rig.core.speaker(1).color, 0);
        // The number again.
        rig.core.name_speaker(0, " ");
        rig.core.name_speaker(1, "Speaker 2");
        assert!(rig.core.transcription.speakers.names.is_empty());
        rig.core.name_speaker(1, &"x".repeat(100));
        assert_eq!(rig.core.speaker(1).name.len(), LONGEST_NAME);
        // Another folder has other people.
        rig.core.details_gen += 1;
        rig.core.tick_transcription();
        assert_eq!(rig.core.speaker(1).name, "Speaker 2");
        assert!(rig.core.transcription.speakers.heard.is_empty());
    }

    #[test]
    fn one_voice_has_no_name() {
        let rig = with_models("one", &[(Some(2), 90)]);
        assert_eq!(named(&rig.core), ["-"]);
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
        assert!(!rig.core.transcript_page().is_empty());
    }

    #[test]
    fn it_says_why_the_models_didnt_come() {
        let mut rig = open("busy", TALK, Does::Status(429));
        look(&mut rig, "the words", |c| !c.transcript_page().is_empty());
        rig.core.toggle_speakers();
        let busy = "Hugging Face is busy. Try again in a few minutes";
        look(&mut rig, "why", |c| c.transcript_status() == busy);
        assert!(matches!(
            rig.core.speakers_offer(),
            SpeakersOffer::Missing(_)
        ));
        assert!(!rig.core.transcript_page().is_empty(), "the text stays");
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 0);
        // After a while it's about the transcript again.
        look(&mut rig, "all of it", all);
        rig.core.now += SAID;
        assert_eq!(rig.core.transcript_status(), "All transcribed");
        let version = rig.core.transcription.speakers.version;
        rig.core.tick_speakers();
        assert_ne!(rig.core.transcription.speakers.version, version);
        // Called off while they come.
        rig.core.toggle_speakers();
        assert_ne!(rig.core.transcript_status(), busy);
        rig.core.toggle_speakers();
        assert!(!rig.core.settings.tell_speakers_apart);
        assert!(rig.core.transcription.speakers.fetch.is_none());
    }

    #[test]
    fn nothing_listens_without_the_tab_or_the_switch() {
        let mut rig = with_models("quiet", TALK);
        rig.core.transcription.speakers.forget();
        rig.core.panels.toggle_inspector(InspectorTab::Transcript);
        for _ in 0..20 {
            rig.core.tick_transcription();
            rig.core.tick_transcript_tab();
            rig.core.tick_speakers();
        }
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::No);
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
        rig.core.panels.toggle_inspector(InspectorTab::Transcript);
        rig.core.settings.tell_speakers_apart = false;
        assert!(until(&mut rig.core, |c| c.current_transcript().is_some()));
        look(&mut rig, "off", |c| {
            c.speakers_offer() == SpeakersOffer::Off
        });
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
    }
}
