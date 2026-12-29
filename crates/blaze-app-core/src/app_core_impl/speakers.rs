//! **"Speaker 1", "Speaker 2" in the Transcript tab** (task #307): the switch, the models it needs, the job that
//! listens, and the names people give them. How speakers are told apart is [`crate::speakers`].
//!
//! It listens to the whole recording once, beside the engine that recognizes the words, and only while the tab is open.
//! It's much quicker than that engine, so the numbers are right from early on and stay the same. They, and the names,
//! are forgotten with the transcripts when the folder is left.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::transcription::{SoundAccess, Transcriber};
use super::*;
use crate::components::State;
use crate::speakers::{Plda, Turn, VoiceNetworks};

/// What a host needs to tell speakers apart.
pub type SpeakerEngine = (Box<dyn VoiceNetworks>, Plda);

/// How often it's looked at while something is going on.
const LOOK: Duration = Duration::from_millis(200);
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
    /// How much of the recording it has listened to, in milliseconds.
    heard: Arc<AtomicU64>,
    began: Instant,
    result: Receiver<Result<Vec<Turn>, Unheard>>,
}

/// Why nobody could be told apart, and whether it's the models that don't open.
struct Unheard {
    why: String,
    models: bool,
}

impl From<String> for Unheard {
    fn from(why: String) -> Unheard {
        let models = false;
        Unheard { why, models }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct Speakers {
    job: Option<Job>,
    /// The components' version when they were last looked at.
    models: u64,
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
    /// The component with the models.
    fn speaker_models(&self) -> Option<&'static str> {
        self.transcription.host.as_ref()?.speaker_models()
    }

    pub fn speakers_offer(&self) -> SpeakersOffer {
        let models = self.speaker_models().filter(|_| self.wants_speech());
        let Some(models) = models.filter(|_| self.components.has_looked()) else {
            return SpeakersOffer::No;
        };
        match self.components.state(models) {
            State::Fetching(part) => SpeakersOffer::Fetching(part),
            State::Missing | State::Waiting => SpeakersOffer::Missing(self.components.size(models)),
            State::Ready if self.settings.tell_speakers_apart => SpeakersOffer::On,
            State::Ready => SpeakersOffer::Off,
        }
    }

    /// The switch in the tab's menu. Without the models it gets them, and while they come it calls that off.
    pub fn toggle_speakers(&mut self) {
        let Some(models) = self.speaker_models() else {
            return;
        };
        let on = match self.speakers_offer() {
            SpeakersOffer::No => return,
            SpeakersOffer::Missing(_) => {
                self.components.get(models, self.now);
                true
            }
            SpeakersOffer::Off => true,
            SpeakersOffer::On => false,
            SpeakersOffer::Fetching(_) => {
                self.components.stop(models);
                false
            }
        };
        let speakers = &mut self.transcription.speakers;
        if !on {
            speakers.job = None;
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
        let models = self.speaker_models()?;
        match self.components.state(models) {
            State::Fetching(part) => {
                let (from, percent) = (self.components.from(models), (part * 100.0) as u32);
                Some(format!("Downloading from {from}… {percent}%"))
            }
            _ => self.components.trouble(models, self.now).map(Into::into),
        }
    }

    pub(super) fn speakers_progress(&self) -> Option<f64> {
        match self.components.state(self.speaker_models()?) {
            State::Fetching(part) => Some(part),
            _ => None,
        }
    }

    /// While it listens to the recording on screen: how far it is, in percent. A recording that doesn't say how long it
    /// is stays at 0.
    pub fn speakers_heard(&self) -> Option<u8> {
        /// What's left is for comparing the voices, which nobody can measure.
        const LISTENING: f64 = 95.0;
        let job = self.transcription.speakers.job.as_ref()?;
        if self.displayed_item != Some(job.item) {
            return None;
        }
        let heard = job.heard.load(Ordering::Relaxed) as f64 / 1000.0;
        let length = self.transcript_length().filter(|l| !l.is_zero());
        let part = length.map_or(0.0, |l| (heard / l.as_secs_f64()).min(1.0));
        Some((part * LISTENING) as u8)
    }

    /// What to say when it's done and there are no names.
    pub(super) fn why_no_speakers(&self) -> Option<&'static str> {
        let item = self.displayed_item?;
        if self.speakers_offer() != SpeakersOffer::On {
            return None;
        }
        let speakers = &self.transcription.speakers;
        if speakers.failed.contains(&item) {
            return Some("The speakers couldn't be told apart");
        }
        let one = speakers.heard.get(&item).is_some_and(Vec::is_empty);
        one.then_some("All transcribed, only one voice")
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
        // Their models are a download, which a layout alone doesn't begin.
        let open = self.transcript_asked_for();
        let models = self.speaker_models().filter(|_| open);
        if let Some(models) = models {
            // Those of another version, or that didn't come the last time.
            match self.settings.tell_speakers_apart {
                true => self.components.wait_for(models, now),
                false => self.components.look_now(now),
            }
        }
        let news = self.components.version();
        let speakers = &mut self.transcription.speakers;
        if std::mem::replace(&mut speakers.models, news) != news {
            speakers.version += 1;
        }
        let item = self.transcription.heard_whole();
        let item = item.filter(|_| open && self.settings.tell_speakers_apart);
        let speakers = &mut self.transcription.speakers;
        if speakers.job.as_ref().map(|j| j.item) != item {
            speakers.job = None;
        }
        let item =
            item.filter(|i| !speakers.heard.contains_key(i) && !speakers.failed.contains(i))?;
        let models = models.filter(|m| self.components.state(m) == State::Ready)?;
        if speakers.job.is_none() {
            let host = self.transcription.host.clone()?;
            let folder = self.components.dir(models)?;
            let film = self.film_in_memory(item);
            let fetch = self.fetches_from_icloud();
            let track = self.other_audio_track(item);
            if blaze_trace() {
                eprintln!("[speakers] item {item}: it listens");
            }
            let job = start(
                host,
                folder,
                Arc::clone(&self.source),
                item,
                (film, track),
                fetch,
            );
            self.transcription.speakers.job = Some(job);
        }
        let speakers = &mut self.transcription.speakers;
        let answer = match speakers.job.as_ref()?.result.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return Some(now + LOOK),
            Err(TryRecvError::Disconnected) => Err("it stopped".to_string().into()),
        };
        let began = speakers.job.take().map(|j| j.began);
        if blaze_trace() {
            let voices = answer.as_ref().map(|turns| {
                let voices: HashSet<usize> = turns.iter().map(|t| t.voice).collect();
                voices.len().max(1)
            });
            let voices = voices.map_err(|e| &e.why);
            let took = began.map(|b| now.saturating_duration_since(b).as_secs_f32());
            eprintln!("[speakers] item {item}: voices {voices:?}, after {took:?} s");
        }
        match answer {
            Ok(turns) => {
                speakers.heard.insert(item, turns);
                speakers.version += 1;
            }
            // The text is there all the same. Leaving the file and coming back tries it again.
            Err(Unheard {
                why,
                models: closed,
            }) => {
                eprintln!("speakers: they can't be told apart: {why}");
                // Models that don't open may be damaged. Those are mended, and then it's tried again.
                if !(closed && self.components.check(models, now)) {
                    self.transcription.speakers.failed.insert(item);
                }
            }
        }
        None
    }
}

fn start(
    host: Arc<dyn Transcriber>,
    models: PathBuf,
    source: Arc<dyn ItemSource>,
    item: usize,
    (playing, track): (Option<crate::video::VideoInput>, Option<usize>),
    fetch: bool,
) -> Job {
    let (send, result) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let heard = Arc::new(AtomicU64::new(0));
    let said = Arc::clone(&heard);
    let listen = move || -> Result<Vec<Turn>, Unheard> {
        let how = SoundAccess {
            playing,
            track,
            fetch,
            fetching: &|| (),
            stop: &stopped,
        };
        let mut sound = host.sound(&source, item, how).map_err(|e| e.to_string())?;
        let engine = host.speaker_engine(&models);
        let (mut networks, plda) = engine.map_err(|why| Unheard { why, models: true })?;
        let tell = |to: Duration| said.store(to.as_millis() as u64, Ordering::Relaxed);
        let turns = crate::speakers::listen(&mut *sound, &mut *networks, &plda, &stopped, &tell)?;
        Ok(turns)
    };
    let spawned = std::thread::Builder::new()
        .name("blaze-speakers".into())
        .spawn(move || {
            let _ = send.send(listen());
        });
    if let Err(e) = spawned {
        eprintln!("speakers: no thread for them: {e}");
    }
    Job {
        item,
        stop,
        heard,
        began: Instant::now(),
        result,
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::effects;
    use super::super::transcription::tests::{playing, until, FakeHost};
    use super::*;
    use crate::components::tests::{component, roots};
    use crate::components::{Components, Kind};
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
        own.speakers = Some("speakers");
        own.talk = talk.to_vec();
        let (mut core, on, id) = playing(&host, 1.0);
        let component = component("speakers", Kind::Data, files, &[]);
        core.components = Components::new(vec![component], roots(&dir));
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
            rig.core.components.tick(rig.core.now);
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
        let size = rig.core.components.size("speakers");
        assert_eq!(size, 300_010);
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::Missing(size));
        assert_eq!(named(&rig.core), ["-"]);
        assert!(!rig.dir.exists(), "nobody asked");
        assert_eq!(rig.core.speakers_heard(), None);
        rig.core.toggle_speakers();
        assert!(matches!(
            rig.core.speakers_offer(),
            SpeakersOffer::Fetching(_)
        ));
        assert!(rig
            .core
            .transcript_status()
            .starts_with("Downloading from 127.0.0.1:"));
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
            let models = rig.core.components.tick(rig.core.now);
            let speakers = rig.core.tick_speakers();
            wake = tab.into_iter().chain(models).chain(speakers).min();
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

    /// It took two minutes and looked as if nothing happened (#327).
    #[test]
    fn it_shows_how_far_it_is() {
        let mut rig = with_models("far", TALK);
        let long: u64 = TALK.iter().map(|t| t.1).sum();
        let (_answer, result) = std::sync::mpsc::channel();
        let heard = Arc::new(AtomicU64::new(0));
        let item = rig.core.displayed_item.unwrap();
        rig.core.transcription.speakers.heard.clear();
        rig.core.transcription.speakers.job = Some(Job {
            item,
            stop: Arc::default(),
            heard: heard.clone(),
            began: Instant::now(),
            result,
        });
        let mut shown = Vec::new();
        for quarter in 0..=5 {
            heard.store(long * 250 * quarter, Ordering::Relaxed);
            assert_eq!(rig.core.transcript_status(), "Telling speakers apart…");
            // The panel is drawn again when this is another one.
            assert_eq!(
                rig.core.transcript_panel().speakers,
                rig.core.speakers_heard()
            );
            shown.push(rig.core.speakers_heard().unwrap());
        }
        // Not full before the names are there, and a length that was a guess doesn't make it more than full.
        assert_eq!(shown, [0, 23, 47, 71, 95, 95]);
        // Of another recording it says nothing.
        rig.core.transcription.speakers.job.as_mut().unwrap().item += 1;
        assert_eq!(rig.core.speakers_heard(), None);
        assert_ne!(rig.core.transcript_status(), "Telling speakers apart…");
    }

    #[test]
    fn one_voice_has_no_name() {
        let rig = with_models("one", &[(Some(2), 90)]);
        assert_eq!(named(&rig.core), ["-"]);
        let status = rig.core.transcript_status();
        assert_eq!(status, "All transcribed, only one voice");
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 1);
        assert!(!rig.core.transcript_page().is_empty());
    }

    #[test]
    fn it_says_why_the_models_didnt_come() {
        let mut rig = open("busy", TALK, Does::Status(429));
        look(&mut rig, "the words", |c| !c.transcript_page().is_empty());
        rig.core.toggle_speakers();
        let busy = " is busy. Try again in a few minutes";
        look(&mut rig, "why", |c| c.transcript_status().ends_with(busy));
        assert!(matches!(
            rig.core.speakers_offer(),
            SpeakersOffer::Missing(_)
        ));
        assert!(!rig.core.transcript_page().is_empty(), "the text stays");
        assert_eq!(rig.host.listened.load(Ordering::Relaxed), 0);
        // After a while it's about the transcript again.
        look(&mut rig, "all of it", all);
        rig.core.now += crate::components::SAID;
        assert_eq!(rig.core.transcript_status(), "All transcribed");
        let version = rig.core.transcription.speakers.version;
        rig.core.components.tick(rig.core.now);
        rig.core.tick_speakers();
        assert_ne!(rig.core.transcription.speakers.version, version);
        // Called off while they come.
        rig.core.toggle_speakers();
        assert!(!rig.core.transcript_status().ends_with(busy));
        rig.core.toggle_speakers();
        assert!(!rig.core.settings.tell_speakers_apart);
        let state = rig.core.components.state("speakers");
        assert!(!matches!(state, State::Fetching(_)), "{state:?}");
    }

    #[test]
    fn damaged_models_are_mended_and_then_the_names_appear() {
        let mut rig = with_models("mended", TALK);
        let file = rig.dir.join("models/voices/b.json");
        std::fs::write(&file, [0; 10]).unwrap();
        rig.core.transcription.speakers.forget();
        look(&mut rig, "no names", |c| named(c) == ["-"]);
        look(&mut rig, "names", |c| c.transcript_speakers()[0].is_some());
        assert_ne!(std::fs::read(&file).unwrap(), [0; 10]);
        // Damaged once more, it's left alone: something else is wrong with this disk.
        std::fs::write(&file, [0; 10]).unwrap();
        rig.core.transcription.speakers.forget();
        let failed = |c: &AppCore| !c.transcription.speakers.failed.is_empty();
        look(&mut rig, "it gives up", failed);
        assert_eq!(rig.core.speakers_offer(), SpeakersOffer::On);
        let status = rig.core.transcript_status();
        assert_eq!(status, "The speakers couldn't be told apart");
        rig.core.toggle_speakers();
        assert_eq!(rig.core.transcript_status(), "All transcribed");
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
