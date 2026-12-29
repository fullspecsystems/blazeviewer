//! **Transcription jobs** (task #305): the engine on a thread of its own, a minute ahead of what's
//! heard, for the film or recording on screen. The rules are in [`crate::transcription`].
//!
//! - **One job in the app**, for the displayed item while it plays (or is paused), when someone asked
//!   for it or Automatic transcription is on. It stops with the file: leaving the item drops the job,
//!   which cancels the piece in progress and drops its sound source, so nothing reads on.
//! - **Pieces one at a time**: the core says which ([`crate::transcription::plan`]), the job reads the
//!   sound, runs the engine and answers. A jump cancels a piece that's no longer wanted.
//! - **What each model heard is kept apart** ([`crate::transcription::store`]), so switching models
//!   goes on from the place heard, and switching back is instant. In RAM only; a new folder clears it.
//! - **No engine, no change**: without a [`Transcriber`] from the host, nothing here runs.
//! - **One model loaded at a time** (task #339): a job that ends hands its open engine back ([`Engines`]), and the
//!   next job with that model takes it instead of loading the model again. A job that starts while another is still
//!   loading it waits for that load. Kept a while after the last job, then let go. And a recording that doesn't play
//!   is given a moment on screen ([`SETTLE`]) before its job starts, so tapping through a folder loads nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Mutex;

use super::speakers::{SpeakerEngine, Speakers};
use super::*;
use crate::transcription::plan::{next_piece, next_piece_whole, Plan, Spans};
use crate::transcription::store::{Key, Store, Transcript};
use crate::transcription::{EngineError, SoundSource, SpeechEngine, Word, RATE};
use crate::video::VideoInput;

/// What a host offers: engines by model, and the sound of an item. Without one there is no
/// transcription at all.
pub trait Transcriber: Send + Sync {
    /// The models that can be used now, the suggested one first.
    fn models(&self) -> Vec<String>;
    fn engine(&self, model: &str) -> Result<Box<dyn SpeechEngine>, EngineError>;
    fn sound(
        &self,
        source: &Arc<dyn ItemSource>,
        item: usize,
        how: SoundAccess,
    ) -> Result<Box<dyn SoundSource>, NoSound>;

    /// The component it needs to tell speakers apart (task #307), by its id. `None`: it can't.
    fn speaker_models(&self) -> Option<&'static str> {
        None
    }

    /// The speech models it offers to download, for the list in Settings (task #305), as components. Empty: none
    /// (the Mac's own engine needs none).
    fn speech_downloads(&self) -> &'static [crate::transcription::catalog::SpeechModel] {
        &[]
    }

    /// The components a downloaded model needs to be heard with, by id: the engine, and its graphics-card part for a
    /// model that uses the card. Empty where the engine comes with the app.
    fn speech_parts(&self, _gpu: bool) -> &'static [&'static str] {
        &[]
    }

    /// From the folder with that component's files.
    fn speaker_engine(&self, _folder: &Path) -> Result<SpeakerEngine, String> {
        Err("speakers can't be told apart here".into())
    }
}

/// How the sound of an item may be opened.
pub struct SoundAccess<'a> {
    /// What a film in an archive plays from. `None` for everything that can be opened by itself.
    pub playing: Option<VideoInput>,
    /// The audio track, when it isn't the default one: its stream's number in the file.
    pub track: Option<usize>,
    /// A video that's only in iCloud may be fetched from there. If not, it's [`NoSound::InCloud`].
    pub fetch: bool,
    /// Called when that begins: it can take a while.
    pub fetching: &'a dyn Fn(),
    /// Set when nobody wants the sound any more. Whatever waits has to look at it.
    pub stop: &'a AtomicBool,
}

/// Why a file can't be heard. Another one may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoSound {
    /// It's in Apple Photos and only in iCloud, and wasn't to be fetched.
    InCloud,
    Because(String),
}

impl From<String> for NoSound {
    fn from(why: String) -> NoSound {
        NoSound::Because(why)
    }
}

impl std::fmt::Display for NoSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoSound::InCloud => "This video is only in iCloud",
            NoSound::Because(why) => why,
        })
    }
}

/// What couldn't be transcribed, and why.
pub(crate) struct Unusable {
    pub key: Key,
    pub why: String,
    /// The language it was to be in, once that was settled.
    pub language: Option<String>,
    /// It's only in iCloud. Once it may be fetched, it's worth another try.
    pub in_cloud: bool,
}

/// How often the core looks for an answer while a piece is in progress.
const POLL: Duration = Duration::from_millis(100);
/// When a piece of a video that comes from iCloud didn't come, how long until it's asked for again.
const REST: Duration = Duration::from_secs(10);
/// How long a recording that doesn't play is on screen before its job starts (task #339): tapping through
/// recordings starts none.
pub(super) const SETTLE: Duration = Duration::from_millis(500);
/// How long an open engine is kept with no job, for the next recording (task #339). It holds the model in memory
/// (and on the graphics card), so not for ever: after the Transcript tab closes, on photos, or with another model
/// chosen, it's let go once this has gone by.
pub(super) const KEEP: Duration = Duration::from_secs(60);
/// How long a job waits for an engine another job is loading or handing back. A job dropped while its sound or a
/// piece is stuck on a drive that doesn't answer may hold it longer; then this one loads its own.
const WAIT: Duration = Duration::from_secs(5);

/// The open engine between jobs (task #339). Loading a model takes hundreds of MB and a moment, and a job that's
/// dropped can't stop a load that has begun, so one is loaded at a time and handed from job to job.
#[derive(Default)]
pub(crate) struct Engines {
    kept: Mutex<Kept>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
enum Kept {
    #[default]
    Nothing,
    /// A job is loading this model.
    Loading(String),
    /// A job has this model's engine. The core has one job at a time, so another that wants it waits for a job
    /// that has been dropped and is handing it back.
    InUse(String),
    /// An open engine nobody uses, since then, with the model it was opened for: kept by that name, not by what the
    /// engine calls itself.
    Ready(String, Box<dyn SpeechEngine>, Instant),
}

impl Engines {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine for `model`: the one kept, the one another job is loading or giving back once it's back, or a new
    /// one. `None` when the job was stopped while it waited. The bool: it was used before.
    fn take(
        &self,
        model: &str,
        host: &dyn Transcriber,
        stop: &AtomicBool,
    ) -> Option<(Opened, bool)> {
        let until = Instant::now() + WAIT;
        let mut kept = self.lock();
        loop {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            let waited_enough = Instant::now() >= until;
            match &*kept {
                Kept::Ready(kept_for, _, _) if kept_for == model => {
                    let Kept::Ready(_, engine, _) =
                        std::mem::replace(&mut *kept, Kept::InUse(model.to_string()))
                    else {
                        unreachable!()
                    };
                    if diag() {
                        eprintln!("transcribe: {model} taken from the one kept");
                    }
                    return Some((Ok(engine), true));
                }
                // Another job is loading it or giving it back, or has another model, which goes when it's back:
                // one model in memory at a time.
                Kept::Loading(_) | Kept::InUse(_) if !waited_enough => {
                    let wait = self.changed.wait_timeout(kept, POLL);
                    kept = wait.unwrap_or_else(|e| e.into_inner()).0;
                }
                // Held too long: this job loads its own, unmarked.
                Kept::Loading(_) | Kept::InUse(_) => {
                    drop(kept);
                    return Some((host.engine(model), false));
                }
                // Nothing, or another model's engine, which goes: one model in memory at a time.
                _ => {
                    let other = std::mem::replace(&mut *kept, Kept::Loading(model.to_string()));
                    drop(kept);
                    drop(other);
                    let engine = host.engine(model);
                    if diag() {
                        eprintln!("transcribe: {model} loaded (ok {})", engine.is_ok());
                    }
                    let mut kept = self.lock();
                    if matches!(&*kept, Kept::Loading(m) if m == model) {
                        *kept = match engine.is_ok() {
                            true => Kept::InUse(model.to_string()),
                            false => Kept::Nothing,
                        };
                    }
                    self.changed.notify_all();
                    return Some((engine, false));
                }
            }
        }
    }

    /// A job is done with the engine it took for `model`: kept for the next one. While another model is loading or in
    /// use it goes.
    fn give_back(&self, model: &str, engine: Box<dyn SpeechEngine>, now: Instant) {
        let mut kept = self.lock();
        if matches!(&*kept, Kept::Loading(m) | Kept::InUse(m) if m != model) {
            return;
        }
        if diag() {
            eprintln!("transcribe: {model} kept for the next recording");
        }
        let old = std::mem::replace(&mut *kept, Kept::Ready(model.to_string(), engine, now));
        drop(kept);
        self.changed.notify_all();
        drop(old);
    }

    /// A job's engine turned out unusable and went: nobody waits for it.
    fn lost(&self, model: &str) {
        let mut kept = self.lock();
        if matches!(&*kept, Kept::Loading(m) | Kept::InUse(m) if m == model) {
            *kept = Kept::Nothing;
        }
        self.changed.notify_all();
    }

    /// When the engine that's kept is to be let go.
    fn idle_until(&self) -> Option<Instant> {
        match &*self.lock() {
            Kept::Ready(_, _, since) => Some(*since + KEEP),
            _ => None,
        }
    }

    /// Let go of an engine no job has wanted for [`KEEP`], on a thread of its own: freeing a model can take a moment.
    fn let_go_if_idle(&self, now: Instant) {
        let mut kept = self.lock();
        if !matches!(&*kept, Kept::Ready(_, _, since) if now.saturating_duration_since(*since) >= KEEP)
        {
            return;
        }
        let old = std::mem::take(&mut *kept);
        drop(kept);
        if diag() {
            eprintln!("transcribe: the engine kept is let go");
        }
        let _ = std::thread::Builder::new()
            .name("blaze-transcribe-free".into())
            .spawn(move || drop(old));
    }

    /// The model of the engine that's kept, for tests.
    #[cfg(test)]
    fn kept_model(&self) -> Option<String> {
        match &*self.lock() {
            Kept::Ready(model, _, _) => Some(model.clone()),
            _ => None,
        }
    }
}

/// A model opened, or why it couldn't be.
type Opened = Result<Box<dyn SpeechEngine>, EngineError>;

/// An engine a job has, handed back when the job's thread ends however it ends, unless it turned out unusable.
struct Lent {
    engine: Option<Box<dyn SpeechEngine>>,
    model: String,
    home: Arc<Engines>,
}

impl Drop for Lent {
    fn drop(&mut self) {
        match self.engine.take() {
            Some(engine) => self.home.give_back(&self.model, engine, Instant::now()),
            None => self.home.lost(&self.model),
        }
    }
}

/// The core's transcription state.
#[derive(Default)]
pub struct Transcription {
    pub(crate) host: Option<Arc<dyn Transcriber>>,
    pub(crate) store: Store,
    job: Option<Job>,
    /// The model chosen; `None` is the host's suggestion.
    pub(crate) model: Option<String>,
    /// Someone asked for it on this item (the Transcribed row, or C on a song).
    pub(crate) wanted_for: Option<usize>,
    /// What C said last on a podcast or another long recording, until Blaze quits. `None`: nothing, so it's as in
    /// Settings.
    pub(crate) recordings: Option<bool>,
    /// C turned subtitles on for videos, so those without any are transcribed. Until Blaze quits, as for `recordings`.
    pub(crate) films: bool,
    /// A language chosen in the menu: it wins over the sound and the tag.
    pub(crate) language: Option<String>,
    /// The Transcribed row was picked in Subtitle Track: its cues show in place of the file's.
    pub(crate) showing: bool,
    /// The whole file is wanted (the Transcript tab is open, #293): after the minute ahead, the job
    /// goes on to the end and then fills what's before.
    pub(crate) whole: bool,
    /// The speech models' downloads, for the list in Settings.
    pub(crate) list: super::model_list::ModelList,
    pub(crate) plan: Plan,
    /// A key is held to race through the files: none of them is transcribed on the way.
    pub(crate) passing_by: bool,
    /// The folder the store belongs to.
    deck_gen: u64,
    /// The engine couldn't be used: said once, and not tried again on this item.
    pub(crate) unusable: Option<Unusable>,
    /// The open engine between jobs (task #339).
    engines: Arc<Engines>,
    /// The recording on screen, and since when: one that doesn't play waits [`SETTLE`] for its job.
    on_screen: Option<(usize, Instant)>,
    pub(super) speakers: Speakers,
}

impl Transcription {
    /// The item that's transcribed from beginning to end, once its sound can be had.
    pub(super) fn heard_whole(&self) -> Option<usize> {
        let job = self.job.as_ref().filter(|j| self.whole && j.opened);
        job.map(|j| j.key.item)
    }
}

impl std::fmt::Debug for Transcription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transcription")
            .field("host", &self.host.is_some())
            .field("job", &self.job.as_ref().map(|j| &j.key))
            .field("model", &self.model)
            .field("transcripts", &self.store.len())
            .finish()
    }
}

/// What the core asks of a job.
enum Ask {
    Piece {
        id: u64,
        from: Duration,
        to: Duration,
        cancel: Arc<AtomicBool>,
    },
    /// Hear only where somebody speaks, from the next piece on ([`SpeechEngine::only_speech`]).
    OnlySpeech(bool),
}

/// What a job answers.
enum Answer {
    Opened {
        length: Option<Duration>,
    },
    /// Where the sound turned out to end.
    Ends(Duration),
    Words {
        id: u64,
        from: Duration,
        to: Duration,
        words: Vec<Word>,
    },
    /// `unheard`: the sound couldn't be read. Otherwise the engine failed.
    Failed {
        id: u64,
        from: Duration,
        to: Duration,
        why: String,
        unheard: bool,
    },
    Unusable(String),
    /// The sound is on its way from iCloud.
    Fetching,
    NoSound(NoSound),
    /// The language the job settled on: the menu's, the sound's or the tag's.
    Language(String),
}

/// A piece in progress.
struct InFlight {
    id: u64,
    from: Duration,
    to: Duration,
    cancel: Arc<AtomicBool>,
    /// When it was asked for, for `PB_TRANSCRIBE_DIAG`.
    asked: std::time::Instant,
}

/// `PB_TRANSCRIBE_DIAG=1`: each piece's place, size and time taken on stderr. Never the words.
fn diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PB_TRANSCRIBE_DIAG").is_some())
}

/// An engine on its own thread, for one transcript.
struct Job {
    key: Key,
    /// The bytes it shares with the player, for a film in an archive.
    film: Option<VideoInput>,
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
    /// Set when the job is dropped: the thread stops at once.
    stop: Arc<AtomicBool>,
    length: Option<Duration>,
    /// What it's transcribing in, once it has decided.
    language: Option<String>,
    opened: bool,
    /// It comes from iCloud.
    fetched: bool,
    /// The last piece didn't come: no other before this.
    rests_until: Option<Instant>,
    in_flight: Option<InFlight>,
    next_id: u64,
    /// What the engine was last told about hearing only where somebody speaks.
    only_speech: bool,
}

impl Drop for Job {
    /// Dropping the job cancels the piece in progress and ends the thread, which drops the engine
    /// and the sound source: nothing reads on after the file is left.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(piece) = &self.in_flight {
            piece.cancel.store(true, Ordering::Release);
        }
    }
}

impl Job {
    fn start(
        key: Key,
        host: Arc<dyn Transcriber>,
        source: Arc<dyn ItemSource>,
        languages: (Option<String>, Option<String>),
        film: Option<VideoInput>,
        fetch: bool,
        only_speech: bool,
        engines: Arc<Engines>,
    ) -> Job {
        let playing = film.clone();
        let (asks, asked) = std::sync::mpsc::channel::<Ask>();
        let (answer, answers) = std::sync::mpsc::channel::<Answer>();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let (item, model, track) = (key.item, key.model.clone(), key.track);
        let spawned = std::thread::Builder::new()
            .name("blaze-transcribe".into())
            .spawn(move || {
                // The sound first: opening it may wait for a drive or for iCloud, and no engine is held meanwhile.
                let how = SoundAccess {
                    playing,
                    track,
                    fetch,
                    fetching: &|| {
                        let _ = answer.send(Answer::Fetching);
                    },
                    stop: &stopped,
                };
                let mut sound = match host.sound(&source, item, how) {
                    Ok(sound) => sound,
                    Err(why) => {
                        let _ = answer.send(Answer::NoSound(why));
                        return;
                    }
                };
                // Dropped while it waited for another job's engine: nothing to say.
                let Some((engine, reused)) = engines.take(&model, host.as_ref(), &stopped) else {
                    return;
                };
                let mut engine = match engine {
                    Ok(engine) => Lent {
                        engine: Some(engine),
                        model: model.clone(),
                        home: Arc::clone(&engines),
                    },
                    Err(e) => {
                        engines.lost(&model);
                        let _ = answer.send(Answer::Unusable(e.to_string()));
                        return;
                    }
                };
                let Some(open) = engine.engine.as_deref_mut() else {
                    return;
                };
                // Names from its tags, so the engine spells them as written. An engine from another
                // recording is told everything afresh: no names of that one, and whether only speech.
                match sound.names() {
                    Some(names) => open.hint(&names),
                    None if reused => open.hint(""),
                    None => {}
                }
                if only_speech || reused {
                    open.only_speech(only_speech);
                }
                let _ = answer.send(Answer::Opened {
                    length: sound.length(),
                });
                let usable = work(open, &mut *sound, languages, &asked, &answer, &stopped);
                if !usable {
                    engine.engine = None; // not handed on
                }
            });
        if let Err(e) = spawned {
            eprintln!("transcription: no thread for the job: {e}");
        }
        Job {
            key,
            film,
            asks,
            answers,
            stop,
            length: None,
            language: None,
            opened: false,
            fetched: false,
            rests_until: None,
            in_flight: None,
            next_id: 0,
            only_speech,
        }
    }

    /// Hear only where somebody speaks, or everything, from the next piece on. What's been heard stays.
    fn set_only_speech(&mut self, on: bool) {
        if on != self.only_speech && self.asks.send(Ask::OnlySpeech(on)).is_ok() {
            self.only_speech = on;
        }
    }

    fn ask(&mut self, from: Duration, to: Duration) {
        self.next_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let piece = Ask::Piece {
            id: self.next_id,
            from,
            to,
            cancel: Arc::clone(&cancel),
        };
        if self.asks.send(piece).is_ok() {
            self.in_flight = Some(InFlight {
                id: self.next_id,
                from,
                to,
                cancel,
                asked: std::time::Instant::now(),
            });
        }
    }

    /// Give up the piece in progress: its answer will be ignored.
    fn cancel_piece(&mut self) {
        if let Some(piece) = self.in_flight.take() {
            piece.cancel.store(true, Ordering::Release);
        }
    }
}

/// The job's thread: pieces in, words out, until it's stopped or the core lets go of it.
fn work(
    engine: &mut dyn SpeechEngine,
    sound: &mut dyn SoundSource,
    (chosen, tag): (Option<String>, Option<String>),
    asked: &Receiver<Ask>,
    answer: &Sender<Answer>,
    stop: &AtomicBool,
) -> bool {
    let mut language = String::new();
    let mut decided = false;
    loop {
        let (id, from, to, cancel) = match asked.recv() {
            Ok(Ask::Piece {
                id,
                from,
                to,
                cancel,
            }) => (id, from, to, cancel),
            Ok(Ask::OnlySpeech(on)) => {
                engine.only_speech(on);
                continue;
            }
            Err(_) => return true,
        };
        if stop.load(Ordering::Acquire) {
            return true;
        }
        if cancel.load(Ordering::Acquire) {
            continue;
        }
        let read = sound.read(from, to.saturating_sub(from), &cancel);
        if cancel.load(Ordering::Acquire) {
            continue; // part of it at most
        }
        let mut samples = match read {
            Ok(s) => s,
            Err(why) => {
                let unheard = true;
                let _ = answer.send(Answer::Failed {
                    id,
                    from,
                    to,
                    why,
                    unheard,
                });
                continue;
            }
        };
        // It ends where nobody speaks, and the next one begins there.
        let whole = samples.len();
        // Less sound than there should be: this is the end, whatever the file said about its length, if it did.
        let wanted = crate::transcription::samples(to.saturating_sub(from));
        let ended = whole + RATE as usize / 10 < wanted && !cancel.load(Ordering::Acquire);
        if !ended {
            samples.truncate(crate::transcription::cut::end(&samples));
        }
        let to = match whole == samples.len() && !ended {
            true => to,
            false => from + Duration::from_secs_f64(samples.len() as f64 / f64::from(RATE)),
        };
        if ended && answer.send(Answer::Ends(to)).is_err() {
            return true;
        }
        // Decided once, on the first piece: the menu, the sound, the tag (see `transcription::language`).
        if !decided {
            let detected = if chosen.is_none() && !engine.languages().is_empty() {
                engine.detect(&samples)
            } else {
                None
            };
            language = crate::transcription::language(chosen.as_deref(), tag.as_deref(), detected);
            decided = true;
            if answer.send(Answer::Language(language.clone())).is_err() {
                return true;
            }
        }
        let result = engine.transcribe(&samples, from, &language, &cancel);
        if stop.load(Ordering::Acquire) {
            return true;
        }
        // Cancelled on the way: the engine stopped part way (or heard only part of the sound), so
        // what it says isn't the whole piece. Saying nothing leaves the place to be done again.
        if cancel.load(Ordering::Acquire) {
            continue;
        }
        let sent = match result {
            Ok(words) => answer.send(Answer::Words {
                id,
                from,
                to,
                words,
            }),
            Err(EngineError::Failed(why)) => answer.send(Answer::Failed {
                id,
                from,
                to,
                why,
                unheard: false,
            }),
            Err(EngineError::Unusable(why)) => {
                let _ = answer.send(Answer::Unusable(why));
                return false;
            }
        };
        if sent.is_err() {
            return true;
        }
    }
}

impl AppCore {
    /// The host's engines (task #305). Without them nothing about transcription changes.
    pub fn set_transcriber(&mut self, host: Option<Arc<dyn Transcriber>>) {
        self.transcription.host = host;
        self.transcription.job = None;
    }

    /// Whether transcription can be offered at all: there's an engine.
    pub fn transcription_available(&self) -> bool {
        self.transcription
            .host
            .as_ref()
            .is_some_and(|h| !h.models().is_empty())
    }

    /// What to tell someone who asks for the words of a file while there's no model yet to hear them with, but one can be
    /// downloaded.
    pub(super) fn needs_a_model(&self) -> Option<&'static str> {
        if self.transcription_available() || self.speech_downloads().is_empty() {
            return None;
        }
        Some(match self.speech_downloading() {
            true => "The speech model is still downloading",
            false => "To transcribe this, download a speech model (Settings ▸ Playback)",
        })
    }

    /// The models on offer, and the one in use.
    pub fn transcription_models(&self) -> (Vec<String>, Option<String>) {
        let models = self
            .transcription
            .host
            .as_ref()
            .map_or_else(Vec::new, |h| h.models());
        let chosen = self.transcription_model();
        (models, chosen)
    }

    /// Use another model, from the place heard; what the first one heard is kept. Remembered for the next start.
    pub fn set_transcription_model(&mut self, model: &str) {
        self.transcription.model = Some(model.to_string());
        self.transcription.unusable = None;
        self.remember_speech_model(Some(model.to_string()));
    }

    pub(super) fn remember_speech_model(&mut self, model: Option<String>) {
        if self.settings.speech_model != model {
            self.settings.speech_model = model;
            if self.persist_prefs {
                self.settings.save();
            }
        }
    }

    /// Transcribe the item on screen (the Transcribed row, or C on a song), or stop.
    pub fn want_transcription(&mut self, on: bool) {
        self.transcription.wanted_for = on.then_some(self.displayed_item).flatten();
    }

    fn transcription_model(&self) -> Option<String> {
        let t = &self.transcription;
        if t.model.is_some() {
            return t.model.clone();
        }
        let models = t.host.as_ref()?.models();
        let saved = self.settings.speech_model.as_ref();
        saved
            .filter(|m| models.contains(m))
            .cloned()
            .or_else(|| models.into_iter().next())
    }

    /// Whether what an engine hears is shown for `item` while it plays. For a film, with subtitles on: the
    /// Transcribed row was picked, or the film has no subtitles to show and C or Automatic transcription asks for it. For a
    /// recording, see [`words_shown`](Self::words_shown).
    pub fn transcription_shown(&self, item: usize) -> bool {
        if !self.transcription_available() {
            return false;
        }
        if self.item_is_audio(item) {
            return self.audio_here().is_some_and(|a| a.item == item) && self.words_shown(item);
        }
        if !self.subtitles.selection.enabled {
            return false;
        }
        if self.transcription.showing {
            return true;
        }
        (self.transcription.films || self.settings.automatic_transcription)
            && self.has_own_subtitles(item) == Some(false)
    }

    /// Whether the words of a recording are shown while it plays. Podcasts, audiobooks and long recordings follow
    /// the last C, or Automatic transcription. A song never has its words recognized without being asked, since
    /// that takes a lot of work for something hardly anyone wants to see.
    pub(super) fn words_shown(&self, item: usize) -> bool {
        let t = &self.transcription;
        let by_itself = t
            .recordings
            .unwrap_or(self.settings.automatic_transcription);
        let asked = t.wanted_for == Some(item) || (by_itself && self.is_recording(item));
        asked && !self.is_module(item)
    }

    /// `C` on a recording. It leaves films' subtitles alone.
    pub(super) fn toggle_words(&mut self, item: usize) {
        if self.is_module(item) {
            self.show_toast("Tracker music has no subtitles");
            return;
        }
        if let Some(how) = self.needs_a_model() {
            self.show_toast_icon(how, ToastIcon::Captions);
            return;
        }
        let on = !self.words_shown(item);
        self.transcription.wanted_for = on.then_some(item);
        if !on || self.is_recording(item) {
            self.transcription.recordings = Some(on);
        }
        let (label, icon) = match on {
            true => (self.transcribed_label(), ToastIcon::Captions),
            false => ("Subtitles off".into(), ToastIcon::CaptionsOff),
        };
        self.show_toast_icon(&label, icon);
    }

    /// The picker row's name: "Transcribed (English)" once the language is known.
    pub fn transcribed_label(&self) -> String {
        match self.transcription_language() {
            Some(l) => format!("Transcribed ({})", language_name(&l)),
            None => "Transcribed".into(),
        }
    }

    /// The language it's transcribed in, or would be: the job's, else the menu's, else the one that's missing, else the
    /// tag's.
    pub fn transcription_language(&self) -> Option<String> {
        let t = &self.transcription;
        let here = |u: &&Unusable| {
            Some(u.key.item) == self.displayed_item && u.key.deck_gen == self.details_gen
        };
        let missing = t.unusable.as_ref().filter(here);
        t.job
            .as_ref()
            .and_then(|j| j.language.clone())
            .or_else(|| t.language.clone())
            .or_else(|| missing.and_then(|u| u.language.clone()))
            .or_else(|| self.displayed_item.and_then(|i| self.audio_tag(i)))
            .filter(|l| !l.is_empty())
    }

    /// Pick the Transcribed row: subtitles on, from the transcription.
    pub(super) fn show_transcription(&mut self) {
        self.transcription.showing = true;
        self.subtitles.selection.enabled = true;
        self.settings.subtitles = true;
        if self.persist_prefs {
            self.settings.save();
        }
        let label = self.transcribed_label();
        self.show_toast_icon(&label, ToastIcon::Captions);
    }

    /// The audio track's language tag, as the file says.
    fn audio_tag(&self, item: usize) -> Option<String> {
        let catalog = self.exif_cache.get(&item)?.media.as_ref()?;
        let tag = crate::subtitle::selected_audio_language(catalog, self.audio_active)?;
        blaze_decode::tracks::language_tag(tag)
    }

    /// Transcribe in this language from now on, whatever the sound or the tag say; `None` lets them
    /// decide again.
    pub fn set_transcription_language(&mut self, language: Option<&str>) {
        self.transcription.language = language.map(str::to_string);
        // Another one may work, and so may the same one, now that it's been downloaded.
        self.transcription.unusable = None;
    }

    /// The language chosen in the menu, if any.
    pub fn transcription_language_chosen(&self) -> Option<&str> {
        self.transcription.language.as_deref()
    }

    /// The item being heard, and where: a film's session or a song's.
    pub(super) fn heard_now(&self) -> Option<(usize, Duration)> {
        let item = self.displayed_item?;
        if let Some(a) = self.audio_here() {
            if a.session.state().is_live() {
                return Some((a.item, a.place_now(self.now)));
            }
        }
        let film = self.displayed_movie()?;
        film.position(self.now).map(|at| (item, at))
    }

    /// The film's audio track that somebody has chosen instead of its default, such as the commentary.
    pub(super) fn other_audio_track(&self, item: usize) -> Option<usize> {
        let film = self.video.as_ref().is_some_and(|v| v.item() == item);
        let chosen = self.audio_active.filter(|_| film)?;
        let catalog = self.exif_cache.get(&item)?.media.as_ref()?;
        if catalog.initial_audio == Some(chosen) {
            return None;
        }
        match catalog.locator(chosen)? {
            blaze_decode::TrackLocator::FfStream(stream) => Some(*stream),
            _ => None,
        }
    }

    /// Which transcript the item on screen would have now.
    pub(super) fn transcript_key(&self) -> Option<(Key, Duration)> {
        self.transcription.host.as_ref()?;
        let (item, heard) = self.read_now()?;
        let wanted = self.transcription.whole
            || self.transcription.wanted_for == Some(item)
            || self.transcription_shown(item)
            || (self.wants_speech() && !self.transcription.passing_by);
        // Only then the engines: the host looks at a folder for its models.
        if !wanted || !self.transcription_available() {
            return None;
        }
        Some((self.transcript_key_of(item)?, heard))
    }

    /// Which transcript an item has: the language asked for, else the tag. The job may still hear another.
    fn transcript_key_of(&self, item: usize) -> Option<Key> {
        let language = self
            .transcription
            .language
            .clone()
            .or_else(|| self.audio_tag(item))
            .unwrap_or_default();
        Some(Key {
            item,
            deck_gen: self.details_gen,
            track: self.other_audio_track(item),
            language,
            model: self.transcription_model()?,
        })
    }

    /// The transcript of the item on screen, as far as it's been heard.
    pub fn current_transcript(&self) -> Option<&Transcript> {
        if let Some((key, _)) = self.transcript_key() {
            return self.transcription.store.get(&key);
        }
        // A Transcript tool that a layout put on screen asks for nothing (task #351). What's been heard of the
        // recording in this session is there to read all the same. Only then the engines, as above.
        use crate::tools::{Shown, Tool};
        let laid_out = self.tools.presented_as(Tool::Transcript) == Some(Shown::ByLayout);
        let item = self
            .displayed_item
            .filter(|_| laid_out && self.transcript_open())?;
        if !self.transcription.store.has(item, self.details_gen) {
            return None;
        }
        self.transcription.store.get(&self.transcript_key_of(item)?)
    }

    /// Transcribe the whole file, not only the minute ahead (the Transcript tab is open, #293); the
    /// minute ahead still comes first.
    pub fn transcribe_whole(&mut self, on: bool) {
        self.transcription.whole = on;
    }

    /// How far the transcript of the item on screen has got, as spans of time, and how long the
    /// recording is when known: for the Transcript tab's progress.
    pub fn transcribed_spans(&self) -> (Spans, Option<Duration>) {
        let spans = self
            .current_transcript()
            .map(|t| t.done().clone())
            .unwrap_or_default();
        let length = self.transcription.job.as_ref().and_then(|j| j.length);
        (spans, length)
    }

    /// The cue being said now, for a song's card (task #305).
    pub fn transcribed_cue(&self) -> Option<crate::cues::SubtitleCue> {
        let (key, heard) = self.transcript_key()?;
        if !self.transcription_shown(key.item) {
            return None; // it's only read in the Transcript tab
        }
        let t = self.transcription.store.get(&key)?;
        t.cue_track().active_at(heard).next().cloned()
    }

    /// An engine is at work, or has been and could go on.
    pub(super) fn is_transcribing(&self) -> bool {
        self.transcription.job.is_some()
    }

    /// A film in an archive. It can only be read from what plays: unpacking it again can take gigabytes.
    pub(super) fn is_packed_film(&self, item: usize) -> bool {
        self.item_is_video(item)
            && !self.source.remote()
            && self.source.media_path(item).is_none()
            && self.source.feature(item).is_none_or(|f| f.dvd.is_none())
    }

    /// Whether the engine should hear only where somebody speaks in `item`: when Settings says so (Skip music and
    /// silence), except in a song, whose lyrics would go (JD, 2026-12-27). A film's or a podcast's singing may be left out.
    fn only_speech(&self, item: usize) -> bool {
        self.settings.whisper_only_speech && !(self.item_is_audio(item) && self.is_song(item))
    }

    /// Whether it isn't known yet if `item` is a song, and that matters for how its first piece is heard. Its tags say so,
    /// and they're being read then.
    fn may_be_a_song(&mut self, item: usize) -> bool {
        use crate::media_details::ProbeState::Loading;
        let matters = self.settings.whisper_only_speech
            && self.item_is_audio(item)
            && !crate::playback_speed::is_book(self.source.name(item));
        let unread = |core: &Self| {
            let known = core.exif_cache.get(&item);
            known.is_none_or(|d| d.brief || d.probe_state == Loading)
        };
        if !matters || !unread(self) {
            return false;
        }
        self.ensure_exif_cached(item);
        unread(self)
    }

    /// Whether this video may be fetched from iCloud for its words: only one that plays. If nobody asked for them
    /// and they'd come by themselves, then as with a photo on screen, and not for a slideshow (the owner, 2026-12-26).
    fn may_fetch_sound(&self, item: usize) -> bool {
        if !self.is_photos_video(item) || self.video.as_ref().is_none_or(|v| v.item() != item) {
            return false;
        }
        let t = &self.transcription;
        let asked = t.showing || t.wanted_for == Some(item) || self.transcript_asked_for();
        let sparing = |l: &crate::library_fetch::LibraryFetch| !l.may_download();
        let unasked = !self.slides.by_itself && !self.library.as_ref().is_some_and(sparing);
        self.video_may_download() && (asked || unasked)
    }

    /// It's on its way from iCloud.
    pub(super) fn fetches_sound(&self) -> bool {
        let t = &self.transcription;
        t.job.as_ref().is_some_and(|j| j.fetched && !j.opened)
            || t.unusable.as_ref().is_some_and(|u| self.will_fetch(u))
    }

    /// What's transcribed comes from there.
    pub(super) fn fetches_from_icloud(&self) -> bool {
        self.transcription.job.as_ref().is_some_and(|j| j.fetched)
    }

    /// It's only in iCloud, and plays now: that's worth another try.
    pub(super) fn will_fetch(&self, u: &Unusable) -> bool {
        u.in_cloud && self.may_fetch_sound(u.key.item)
    }

    /// The bytes of the film in an archive that's playing, if it's this one.
    pub(super) fn film_in_memory(&self, item: usize) -> Option<VideoInput> {
        let playing = self.video.as_ref().filter(|v| v.item() == item)?;
        playing.input().filter(VideoInput::is_in_memory)
    }

    /// Run the job: start or drop it, take its answers, ask for the next piece. Returns when to look
    /// again.
    pub(super) fn tick_transcription(&mut self) -> Option<Instant> {
        let wake = self.tick_transcription_jobs();
        // Whatever the job is doing (none, one for this item, one that couldn't open its sound), an engine nobody
        // has wanted for a while goes, and the tick wakes for it.
        let engines = &self.transcription.engines;
        engines.let_go_if_idle(self.now);
        [wake, engines.idle_until()].into_iter().flatten().min()
    }

    fn tick_transcription_jobs(&mut self) -> Option<Instant> {
        if self.transcription.deck_gen != self.details_gen {
            self.transcription.deck_gen = self.details_gen;
            self.transcription.store.clear();
            self.transcription.speakers.forget();
            self.transcription.wanted_for = None;
            self.transcription.job = None;
        }
        // Since when the item on screen has been there, wanted or not: pressing W on a recording someone has been
        // looking at starts at once.
        match (self.displayed_item, self.transcription.on_screen) {
            (Some(item), Some((was, _))) if item == was => {}
            (Some(item), _) => self.transcription.on_screen = Some((item, self.now)),
            (None, _) => self.transcription.on_screen = None,
        }
        let Some((key, heard)) = self.transcript_key() else {
            // Not wanted, nothing heard, or the file was left: the job goes, and its reading with it. The engine it
            // had is kept a while for the next recording, then let go.
            self.transcription.job = None;
            return None;
        };
        let fetch = self.may_fetch_sound(key.item);
        let mut once_more = false;
        let unusable = self.transcription.unusable.as_ref();
        if let Some(u) = unusable.filter(|u| u.key == key) {
            if !self.will_fetch(u) {
                return None;
            }
            self.transcription.unusable = None;
            once_more = true;
        }
        if self.transcription.job.as_ref().map(|j| &j.key) != Some(&key) {
            self.transcription.job = None;
        }
        let film = self.film_in_memory(key.item);
        if self.is_packed_film(key.item) {
            match (&film, &self.transcription.job) {
                // It isn't playing, or it's still being unpacked.
                (None, None) => return self.video.is_some().then(|| self.now + POLL),
                // Played once more, it has been unpacked once more. One copy is enough.
                (Some(now), Some(job)) if !same_film(job.film.as_ref(), now) => {
                    self.transcription.job = None;
                }
                _ => {}
            }
        }
        if self.transcription.job.is_none()
            && (self.transcription.passing_by || self.may_be_a_song(key.item))
        {
            return Some(self.now + POLL);
        }
        // A recording that doesn't play waits a moment on screen before its job starts (task #339).
        let since = match self.transcription.on_screen {
            Some((item, since)) if item == key.item => since,
            _ => self.now,
        };
        let plays = self.heard_now().is_some_and(|(item, _)| item == key.item);
        if self.transcription.job.is_none() && !plays && self.now < since + SETTLE {
            return Some(since + SETTLE);
        }
        let only_speech = self.only_speech(key.item);
        if self.transcription.job.is_none() {
            let host = self.transcription.host.clone()?;
            let mut job = Job::start(
                key.clone(),
                host,
                Arc::clone(&self.source),
                (
                    self.transcription.language.clone(),
                    self.audio_tag(key.item),
                ),
                film,
                fetch,
                only_speech,
                Arc::clone(&self.transcription.engines),
            );
            job.fetched = once_more; // that's known already
            self.transcription.job = Some(job);
        }
        if let Some(job) = self.transcription.job.as_mut() {
            job.set_only_speech(only_speech); // Settings changed it: from the next piece on
        }
        self.take_transcription_answers(&key);
        let job = self.transcription.job.as_mut()?;
        if !job.opened {
            return Some(self.now + POLL);
        }
        let (plan, whole) = (self.transcription.plan, self.transcription.whole);
        let done = self
            .transcription
            .store
            .get(&key)
            .map(|t| t.done().clone())
            .unwrap_or_default();
        let job = self.transcription.job.as_mut()?;
        // A piece that's no longer near what's heard (after a jump) gives way to the minute ahead. With
        // the whole file wanted it's still wanted, so it goes on unless the minute ahead needs the engine.
        if let Some(piece) = &job.in_flight {
            let near = piece.to > heard.saturating_sub(plan.back) && piece.from < heard + plan.lead;
            let needed = !whole || next_piece(&done, heard, job.length, &plan).is_some();
            if !near && needed {
                job.cancel_piece();
            }
        }
        if let Some(until) = job.rests_until.filter(|&t| self.now < t) {
            return Some(until);
        }
        if job.in_flight.is_none() {
            job.rests_until = None;
            let next = if whole {
                next_piece_whole(&done, heard, job.length, &plan)
            } else {
                next_piece(&done, heard, job.length, &plan)
            };
            if let Some((from, to)) = next {
                job.ask(from, to);
            }
        }
        job.in_flight.is_some().then(|| self.now + POLL)
    }

    fn take_transcription_answers(&mut self, key: &Key) {
        loop {
            let Some(job) = self.transcription.job.as_mut() else {
                return;
            };
            let answer = match job.answers.try_recv() {
                Ok(a) => a,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    job.in_flight = None;
                    return;
                }
            };
            match answer {
                Answer::Language(language) => job.language = Some(language),
                Answer::Fetching => job.fetched = true,
                Answer::Ends(at) => job.length = Some(at),
                Answer::Opened { length } => {
                    job.length = length;
                    job.opened = true;
                }
                Answer::Words {
                    id,
                    from,
                    to,
                    words,
                } => {
                    if let Some(piece) = job.in_flight.take_if(|p| p.id == id) {
                        if diag() {
                            eprintln!(
                                "transcribe: {} {:.1}-{:.1} s: {} words in {} ms",
                                key.model,
                                from.as_secs_f64(),
                                to.as_secs_f64(),
                                words.len(),
                                piece.asked.elapsed().as_millis()
                            );
                        }
                    }
                    let words = words
                        .into_iter()
                        .filter(|w| w.end >= w.start && !w.text.trim().is_empty())
                        .collect();
                    self.transcription.store.entry(key).add(from, to, words);
                }
                Answer::Failed {
                    id,
                    from,
                    to,
                    why,
                    unheard,
                } => {
                    if job.in_flight.as_ref().is_some_and(|p| p.id == id) {
                        job.in_flight = None;
                    }
                    eprintln!("transcription: a piece failed: {why}");
                    if unheard && job.fetched {
                        // The network may be back soon. Until then it's not transcribed, and says so.
                        job.rests_until = Some(self.now + REST);
                        continue;
                    }
                    // Marked done, empty, so it isn't asked for again and again.
                    self.transcription
                        .store
                        .entry(key)
                        .add(from, to, Vec::new());
                }
                Answer::Unusable(_) | Answer::NoSound(_) => {
                    let (why, of_this_file, in_cloud) = match answer {
                        Answer::NoSound(why) => (why.to_string(), true, why == NoSound::InCloud),
                        Answer::Unusable(why) => (why, false, false),
                        _ => unreachable!(),
                    };
                    let job = self.transcription.job.take();
                    self.transcription.unusable = Some(Unusable {
                        key: key.clone(),
                        why: why.clone(),
                        language: job.and_then(|mut j| j.language.take()),
                        in_cloud,
                    });
                    // The open tab says it itself. With Automatic transcription nobody has asked about this file,
                    // and there may be many like it.
                    let t = &self.transcription;
                    let asked = t.showing || t.wanted_for == Some(key.item);
                    if self.transcript_open() {
                        // Its text hasn't changed, and nothing else may move for a while.
                        self.emit_panels_changed();
                    } else if asked || !of_this_file {
                        self.show_toast(&format!("Can't transcribe: {why}"));
                    }
                    return;
                }
            }
        }
    }
}

fn same_film(a: Option<&VideoInput>, b: &VideoInput) -> bool {
    let data = |v: &VideoInput| match v {
        VideoInput::Bytes { data, .. } => Some(Arc::as_ptr(data)),
        _ => None,
    };
    a.and_then(data) == data(b)
}

/// "English" for "en-US": where it's spoken doesn't matter to someone who hears it.
pub fn language_name(tag: &str) -> String {
    let language = tag.split(['-', '_']).next().unwrap_or(tag);
    blaze_decode::tracks::language_display(language)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::audio_play::tests::{effects, sample, song_core};
    use super::*;
    use crate::transcription::fake::{Behaviour, FakeEngine, FakeSound};
    use crate::video::{AudioClockState, VideoSessionId};
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    /// A host with fake engines: one per model, all behaving the same.
    pub(in crate::app_core_impl) struct FakeHost {
        behaviour: Behaviour,
        pub models: Vec<String>,
        length: Duration,
        keeps_it_quiet: AtomicBool,
        /// Its files can't be heard.
        pub no_sound: AtomicBool,
        /// They're only in iCloud, and don't get here before this is `false`.
        pub in_cloud: AtomicBool,
        pub on_its_way: AtomicBool,
        /// What it needs to tell speakers apart, and who speaks for how many seconds.
        pub speakers: Option<&'static str>,
        /// The speech models it offers.
        pub downloads: &'static [crate::transcription::catalog::SpeechModel],
        /// What they need: (for every model, for a model that uses the graphics card).
        pub parts: (&'static [&'static str], &'static [&'static str]),
        pub talk: Vec<(Option<usize>, u64)>,
        /// How often somebody listened for that.
        pub listened: AtomicUsize,
        /// How often the models were asked for: a real host may look at its folder for that.
        pub models_asked: AtomicUsize,
        /// How many pieces don't come.
        pub lost: Arc<AtomicUsize>,
        /// Fetches that were called off.
        pub called_off: AtomicUsize,
        asked: Arc<AtomicUsize>,
        cancelled: Arc<AtomicUsize>,
        sounds: Mutex<Vec<Arc<()>>>,
        inputs: Mutex<Vec<Option<VideoInput>>>,
        /// What its recordings' tags say.
        pub names: Mutex<Option<String>>,
        /// What its engines were told.
        pub hinted: Arc<Mutex<Option<String>>>,
        /// What its engines were told about hearing only where somebody speaks.
        pub only_speech: Arc<Mutex<Vec<bool>>>,
        /// How many engines it has made (each loads its model), and how many are still open.
        pub made: AtomicUsize,
        pub alive: Arc<AtomicUsize>,
        /// What its engines call themselves, when that isn't the model's name.
        pub calls_itself: Mutex<Option<String>>,
    }

    impl FakeHost {
        pub fn new(behaviour: Behaviour) -> Arc<FakeHost> {
            FakeHost::sized(behaviour, Duration::from_secs(600))
        }

        /// Offering `catalog` for download.
        pub fn with_downloads(
            behaviour: Behaviour,
            catalog: &'static [crate::transcription::catalog::SpeechModel],
        ) -> Arc<FakeHost> {
            let mut host = FakeHost::new(behaviour);
            Arc::get_mut(&mut host).unwrap().downloads = catalog;
            host
        }

        /// With no model at all, as on a computer where no engine works.
        pub fn with_engine(behaviour: Behaviour, engine: bool) -> Arc<FakeHost> {
            let mut host = FakeHost::new(behaviour);
            if !engine {
                Arc::get_mut(&mut host).unwrap().models.clear();
            }
            host
        }

        pub fn sized(behaviour: Behaviour, length: Duration) -> Arc<FakeHost> {
            Arc::new(FakeHost {
                behaviour,
                models: vec!["fast".into(), "good".into()],
                length,
                keeps_it_quiet: AtomicBool::new(false),
                no_sound: AtomicBool::new(false),
                in_cloud: AtomicBool::new(false),
                on_its_way: AtomicBool::new(false),
                speakers: None,
                downloads: &[],
                parts: (&[], &[]),
                talk: Vec::new(),
                listened: AtomicUsize::new(0),
                models_asked: AtomicUsize::new(0),
                lost: Arc::default(),
                called_off: AtomicUsize::new(0),
                asked: Arc::default(),
                cancelled: Arc::default(),
                sounds: Mutex::default(),
                inputs: Mutex::default(),
                names: Mutex::default(),
                hinted: Arc::default(),
                only_speech: Arc::default(),
                made: AtomicUsize::new(0),
                alive: Arc::default(),
                calls_itself: Mutex::default(),
            })
        }

        /// What each sound source was opened from, where it's something that plays.
        pub fn inputs(&self) -> Vec<Option<VideoInput>> {
            self.inputs.lock().unwrap().clone()
        }

        /// Sound sources still held by a job.
        pub fn sounds_held(&self) -> usize {
            self.sounds
                .lock()
                .unwrap()
                .iter()
                .filter(|a| Arc::strong_count(a) > 1)
                .count()
        }
    }

    impl Transcriber for FakeHost {
        fn models(&self) -> Vec<String> {
            self.models_asked.fetch_add(1, Ordering::Relaxed);
            self.models.clone()
        }

        fn engine(&self, model: &str) -> Result<Box<dyn SpeechEngine>, EngineError> {
            let name = self.calls_itself.lock().unwrap().clone();
            let mut e = FakeEngine::new(name.as_deref().unwrap_or(model), self.behaviour.clone());
            e.asked = Arc::clone(&self.asked);
            e.cancelled = Arc::clone(&self.cancelled);
            e.hinted = Arc::clone(&self.hinted);
            e.only_speech = Arc::clone(&self.only_speech);
            self.made.fetch_add(1, Ordering::SeqCst);
            self.alive.fetch_add(1, Ordering::SeqCst);
            e.alive = Some(Arc::clone(&self.alive));
            Ok(Box::new(e))
        }

        fn sound(
            &self,
            _source: &Arc<dyn ItemSource>,
            _item: usize,
            how: SoundAccess,
        ) -> Result<Box<dyn SoundSource>, NoSound> {
            self.inputs.lock().unwrap().push(how.playing);
            if self.no_sound.load(Ordering::Relaxed) {
                return Err("This video has no sound".to_string().into());
            }
            if self.in_cloud.load(Ordering::Relaxed) {
                if !how.fetch {
                    return Err(NoSound::InCloud);
                }
                (how.fetching)();
                while self.on_its_way.load(Ordering::Relaxed) {
                    if how.stop.load(Ordering::Relaxed) {
                        self.called_off.fetch_add(1, Ordering::Relaxed);
                        return Err("called off".to_string().into());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            if !self.talk.is_empty() {
                return Ok(Box::new(crate::speakers::tests::talk(&self.talk)));
            }
            let mut s = FakeSound::new(self.length);
            s.keeps_it_quiet = self.keeps_it_quiet.load(Ordering::Relaxed);
            s.lost = Arc::clone(&self.lost);
            s.names = self.names.lock().unwrap().clone();
            self.sounds.lock().unwrap().push(Arc::clone(&s.alive));
            Ok(Box::new(s))
        }

        fn speaker_models(&self) -> Option<&'static str> {
            self.speakers
        }

        fn speech_parts(&self, gpu: bool) -> &'static [&'static str] {
            if gpu {
                self.parts.1
            } else {
                self.parts.0
            }
        }

        fn speech_downloads(&self) -> &'static [crate::transcription::catalog::SpeechModel] {
            self.downloads
        }

        fn speaker_engine(&self, folder: &Path) -> Result<SpeakerEngine, String> {
            use crate::speakers::tests::{plda, FakeNetworks};
            let file = std::fs::read(folder.join("b.json")).unwrap();
            if file.iter().all(|b| *b == 0) {
                return Err("damaged".into());
            }
            self.listened.fetch_add(1, Ordering::Relaxed);
            Ok((Box::new(FakeNetworks::default()), plda()))
        }
    }

    /// A song playing at `at`, with a fake host.
    pub(in crate::app_core_impl) fn playing(
        host: &Arc<FakeHost>,
        at: f64,
    ) -> (AppCore, crate::audio::Forced, VideoSessionId) {
        let (mut core, on) = song_core();
        core.set_transcriber(Some(host.clone()));
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.audio_track_duration(id.0, Some(Duration::from_secs(600)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, at));
        effects(&mut core);
        (core, on, id)
    }

    /// Tick until `done` or 3 s go by.
    pub(in crate::app_core_impl) fn until(
        core: &mut AppCore,
        done: impl Fn(&AppCore) -> bool,
    ) -> bool {
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            core.now = Instant::now();
            core.tick_transcription();
            if done(core) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn covered(core: &AppCore) -> Vec<(u64, u64)> {
        core.current_transcript()
            .map(|t| {
                t.done()
                    .as_slice()
                    .iter()
                    .map(|&(a, b)| (a.as_secs(), b.as_secs()))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn without_an_engine_or_without_asking_nothing_happens() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        assert!(!core.transcription_available());
        assert!(core.tick_transcription().is_none());
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        assert!(core.transcription_available());
        assert!(core.tick_transcription().is_none(), "nobody asked");
        assert_eq!(host.asked.load(Ordering::Acquire), 0);
    }

    /// Browsing photos asks the host nothing about speech: its models are a look at a folder, from the event thread
    /// (0.11.1 review).
    #[test]
    fn browsing_photos_doesnt_ask_for_the_models() {
        let host = FakeHost::new(Behaviour::Answers);
        let mut core = crate::app_core_impl::test_support::test_core();
        core.source =
            crate::app_core_impl::test_support::photos_named(&["a.jpg", "b.jpg", "c.jpg"]);
        core.set_transcriber(Some(host.clone()));
        for i in 0..300 {
            core.displayed_item = Some(i % 3);
            core.target_item = Some(i % 3);
            core.now += Duration::from_millis(16);
            core.tick();
            let _ = core.inspector_tabs();
        }
        assert_eq!(host.models_asked.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn asked_for_it_keeps_a_minute_ahead_and_the_words_become_cues() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| covered(c)
            .last()
            .is_some_and(|&(_, b)| b >= 61)));
        assert_eq!(covered(&core)[0].0, 0, "from just before the place heard");
        let t = core.current_transcript().unwrap();
        assert!(t.words().iter().any(|w| w.text == " w1000"));
        assert!(!t.cue_track().is_empty());
        assert!(
            core.transcribed_cue().is_some(),
            "something is being said at 1 s"
        );
    }

    #[test]
    fn automatic_transcription_needs_no_asking() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.settings.automatic_transcription = true;
        assert!(until(&mut core, |c| !covered(c).is_empty()));
    }

    /// Music plays while someone has subtitles on for films, or transcription on for podcasts.
    #[test]
    fn a_song_is_never_transcribed_unasked() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, id) = playing(&host, 1.0);
        core.native_toast = true;
        core.audio_track_duration(id.0, Some(Duration::from_secs(240)));
        core.subtitles.selection.enabled = true;
        core.settings.automatic_transcription = true;
        core.tick_transcription();
        assert!(core.transcript_key().is_none() && host.sounds_held() == 0);
        // C asks for this one. It says so, and films' subtitles stay as they were.
        core.dispatch_action(Action::ToggleSubtitles);
        assert_eq!(core.toast_native.as_ref().unwrap().message, "Transcribed");
        assert!(until(&mut core, |c| c.transcribed_cue().is_some()));
        assert!(core.subtitles.selection.enabled);
        assert_eq!(core.transcription.recordings, None, "podcasts aren't meant");
        core.dispatch_action(Action::ToggleSubtitles);
        assert_eq!(core.toast_native.as_ref().unwrap().message, "Subtitles off");
        assert!(core.transcribed_cue().is_none() && core.subtitles.selection.enabled);
    }

    #[test]
    fn c_on_a_podcast_holds_for_the_next_one() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.tick_transcription();
        assert!(core.transcript_key().is_none(), "nobody asked");
        core.dispatch_action(Action::ToggleSubtitles);
        assert!(core.transcription_shown(0));
        core.transcription.wanted_for = None; // as on the next one
        assert!(core.transcription_shown(0));
        // Off is off, also when Settings say it should happen by itself.
        core.settings.automatic_transcription = true;
        core.dispatch_action(Action::ToggleSubtitles);
        assert!(!core.transcription_shown(0));
        // The tab reads it all the same, without words on the card.
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert!(core.transcribed_cue().is_none());
    }

    /// Whoever turns it on expects to see something, and subtitles are off for most people.
    #[test]
    fn turning_automatic_transcription_on_turns_subtitles_on() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.subtitles.selection.enabled = false;
        core.settings.subtitles = false;
        core.transcription.recordings = Some(false);
        let mut new = core.settings.clone();
        new.automatic_transcription = true;
        core.apply_settings(new.clone());
        assert!(core.subtitles.selection.enabled && core.settings.subtitles);
        assert!(core.transcription_shown(0));
        // Later changes leave C's choice alone.
        core.subtitles.selection.enabled = false;
        core.settings.subtitles = false;
        new = core.settings.clone();
        new.show_image_info = !new.show_image_info;
        core.apply_settings(new);
        assert!(!core.subtitles.selection.enabled);
    }

    #[test]
    fn a_jump_cancels_a_piece_that_isnt_wanted_and_starts_at_the_new_place() {
        let host = FakeHost::new(Behaviour::Never);
        let (mut core, _on, id) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |_| host.asked.load(Ordering::Acquire) == 1));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 300.0));
        assert!(until(&mut core, |_| host.cancelled.load(Ordering::Acquire) == 1));
        assert!(until(&mut core, |_| host.asked.load(Ordering::Acquire) == 2));
        let job = core.transcription.job.as_ref().unwrap();
        let piece = job.in_flight.as_ref().unwrap();
        // It has played on for a moment since.
        let from = piece.from.abs_diff(Duration::from_millis(298_500));
        assert!(from < Duration::from_millis(500), "{:?}", piece.from);
        core.tick_transcription();
        assert!(
            covered(&core).is_empty(),
            "a cancelled piece wasn't heard, so it isn't counted as done: {:?}",
            covered(&core)
        );
    }

    #[test]
    fn with_the_whole_file_wanted_it_goes_to_the_end_and_fills_what_was_before() {
        let host = FakeHost::sized(Behaviour::Answers, Duration::from_secs(150));
        let (mut core, _on, _) = playing(&host, 1.0);
        core.audio_track_duration(
            core.audio_play.as_ref().unwrap().session.id().0,
            Some(Duration::from_secs(150)),
        );
        core.video_audio_clock(sample(
            core.audio_play.as_ref().unwrap().session.id(),
            AudioClockState::Playing,
            60.0,
        ));
        core.transcribe_whole(true);
        assert!(
            until(&mut core, |c| covered(c) == vec![(0, 150)]),
            "{:?}",
            covered(&core)
        );
        let (spans, length) = core.transcribed_spans();
        assert_eq!(length, Some(Duration::from_secs(150)));
        assert!(spans.covers(Duration::ZERO, Duration::from_secs(150)));
    }

    #[test]
    fn a_film_that_doesnt_say_how_long_it_is_ends_where_its_sound_ends() {
        for (seconds, asks) in [(100, 5), (68, 4)] {
            let host = FakeHost::sized(Behaviour::Answers, Duration::from_secs(seconds));
            host.keeps_it_quiet.store(true, Ordering::Relaxed);
            let (mut core, _on, _) = playing(&host, 1.0);
            core.transcribe_whole(true);
            assert!(
                until(&mut core, |c| c.transcribed_spans().1.is_some()),
                "{:?}",
                covered(&core)
            );
            for _ in 0..20 {
                core.tick_transcription();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(covered(&core), [(0, seconds)]);
            let (_, length) = core.transcribed_spans();
            assert_eq!(length, Some(Duration::from_secs(seconds)));
            let asked = host.asked.load(Ordering::Relaxed);
            assert!(asked <= asks, "{asked} pieces for {seconds} s");
        }
    }

    #[test]
    fn the_names_its_tags_give_go_to_the_engine() {
        let host = FakeHost::new(Behaviour::Answers);
        *host.names.lock().unwrap() = Some("Night Ferries, by Siobhan Quigley.".into());
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert_eq!(
            host.hinted.lock().unwrap().as_deref(),
            Some("Night Ferries, by Siobhan Quigley.")
        );
    }

    /// Skip music and silence: the engine is told when the job starts, and told again when Settings changes, from the
    /// next piece on. What it has heard stays.
    #[test]
    fn skip_music_and_silence_reaches_the_engine_and_follows_settings() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        spoken(&mut core); // a podcast, not a song
        core.settings.whisper_only_speech = true;
        core.want_transcription(true);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert_eq!(*host.only_speech.lock().unwrap(), [true]);
        core.settings.whisper_only_speech = false;
        let told = |_: &AppCore| host.only_speech.lock().unwrap().len() == 2;
        assert!(until(&mut core, told), "{:?}", host.only_speech);
        assert_eq!(*host.only_speech.lock().unwrap(), [true, false]);
        assert!(!covered(&core).is_empty(), "what was heard stays");
    }

    /// A podcast that begins with music: whether it's a song is only known once its tags have been read.
    #[test]
    fn the_first_piece_waits_until_its_known_whether_its_a_song() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.settings.whisper_only_speech = true;
        let reading = crate::app_core::ItemDetails {
            probe_state: crate::media_details::ProbeState::Loading,
            ..Default::default()
        };
        core.exif_cache.insert(0, reading);
        core.want_transcription(true);
        for _ in 0..5 {
            core.now += POLL;
            core.tick_transcription();
        }
        assert!(core.transcription.job.is_none(), "it isn't known yet");
        spoken(&mut core);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert_eq!(*host.only_speech.lock().unwrap(), [true]);
    }

    /// A recording that's spoken, as Details finds it.
    fn spoken(core: &mut AppCore) {
        let track = crate::track_details::Track {
            spoken: true,
            ..Default::default()
        };
        known(core, track);
    }

    fn known(core: &mut AppCore, track: crate::track_details::Track) {
        let details = crate::app_core::ItemDetails {
            track: Some(track),
            probe_state: crate::media_details::ProbeState::Ready,
            ..Default::default()
        };
        core.exif_cache.insert(0, details);
    }

    /// A film's commentary, or another language: the words are those of the track that's heard.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn another_audio_track_has_its_own_words() {
        const FILM: &[u8] =
            include_bytes!("../../../blaze-decode/tests/fixtures/video/multitrack.mkv");
        let input = VideoInput::Bytes {
            data: Arc::new(FILM.to_vec()),
            name: "f.mkv".into(),
        };
        let catalog = blaze_decode::ff_probe_tracks(&input, 1).unwrap();
        let tracks: Vec<_> = catalog.audio.tracks.iter().map(|t| t.id).collect();
        let first = catalog.initial_audio.unwrap();
        let other = tracks.into_iter().find(|&t| t != first).unwrap();
        let Some(blaze_decode::TrackLocator::FfStream(stream)) = catalog.locator(other) else {
            panic!("it has a number");
        };
        let stream = *stream;
        let mut core = crate::app_core_impl::test_support::core_with_a_native_video();
        let details = crate::app_core::ItemDetails {
            media: Some(catalog),
            probe_state: crate::media_details::ProbeState::Ready,
            ..Default::default()
        };
        core.exif_cache.insert(0, details);
        assert_eq!(core.other_audio_track(0), None, "the player hasn't said");
        core.audio_active = Some(first);
        assert_eq!(core.other_audio_track(0), None);
        core.audio_active = Some(other);
        assert_eq!(core.other_audio_track(0), Some(stream));
        assert_eq!(core.other_audio_track(1), None, "that's another film");
    }

    /// The Transcript tab wants all of a recording, but not of the ones that only go by.
    #[test]
    fn holding_a_key_with_the_tab_open_starts_no_engine() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.transcribe_whole(true);
        core.transcription.passing_by = true;
        core.tick_transcription();
        assert!(core.transcription.job.is_none());
        core.transcription.passing_by = false;
        assert!(until(&mut core, |c| !covered(c).is_empty()));
    }

    /// Songs keep their lyrics with it on: a song's engine is never told.
    #[test]
    fn a_song_keeps_its_lyrics_when_music_and_silence_are_skipped() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        known(&mut core, Default::default());
        core.settings.whisper_only_speech = true;
        core.want_transcription(true);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert!(host.only_speech.lock().unwrap().is_empty());
    }

    /// A film and an audiobook hear only where somebody speaks; a song doesn't. Off unless chosen.
    #[test]
    fn only_songs_are_left_alone() {
        let _on = crate::audio::force(true);
        let dir = std::env::temp_dir().join(format!("blaze-only-speech-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["song.flac", "film.mp4", "book.m4b"]
            .iter()
            .map(|n| dir.join(n))
            .collect();
        for f in &files {
            std::fs::write(f, b"").unwrap();
        }
        let mut core = crate::app_core_impl::test_support::test_core();
        core.source = Arc::new(blaze_source::FsSource::new(files));
        let at = |core: &AppCore, name: &str| {
            (0..core.source.len())
                .find(|&i| core.source.name(i).ends_with(name))
                .unwrap()
        };
        let (song, film, book) = (
            at(&core, "song.flac"),
            at(&core, "film.mp4"),
            at(&core, "book.m4b"),
        );
        assert!(core.item_is_audio(song) && core.item_is_audio(book));
        assert!(!core.only_speech(film), "off unless chosen");
        core.settings.whisper_only_speech = true;
        assert!(!core.only_speech(song), "a song");
        assert!(core.only_speech(film), "a film");
        assert!(core.only_speech(book), "an audiobook");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn leaving_the_file_stops_the_job_and_its_reading() {
        let host = FakeHost::new(Behaviour::Late(Duration::from_millis(200)));
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |_| host.sounds_held() == 1));
        core.stop_audio();
        core.displayed_item = None;
        core.tick_transcription();
        assert!(core.transcription.job.is_none());
        assert!(
            until(&mut core, |_| host.sounds_held() == 0),
            "the sound source was let go"
        );
    }

    #[test]
    fn another_model_goes_on_from_the_place_heard_and_the_first_is_kept() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, id) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| covered(c)
            .last()
            .is_some_and(|&(_, b)| b >= 61)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 20.0));
        core.set_transcription_model("good");
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        assert_eq!(
            covered(&core)[0].0,
            18,
            "from just before the place heard, not the start"
        );
        assert_eq!(
            core.transcription.store.len(),
            2,
            "what the first model heard is kept"
        );
        core.set_transcription_model("fast");
        core.tick_transcription();
        assert!(
            covered(&core).last().is_some_and(|&(_, b)| b >= 61),
            "back at once"
        );
    }

    #[test]
    fn wrong_answers_are_sorted_out_and_failures_dont_stop_the_job() {
        let host = FakeHost::new(Behaviour::Wrong);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| covered(c)
            .last()
            .is_some_and(|&(_, b)| b >= 61)));
        let t = core.current_transcript().unwrap();
        assert!(
            t.words().windows(2).all(|w| w[0].start <= w[1].start),
            "in order"
        );
        let has = |text: &str| t.words().iter().any(|w| w.text.trim() == text);
        assert!(!has("after"), "a word outside its piece is dropped");
        assert!(
            !has("backwards") && !has(""),
            "a word ending before it starts, or empty"
        );
        assert!(t
            .words()
            .iter()
            .all(|w| t.done().holding(w.start).is_some()));

        let host = FakeHost::new(Behaviour::Fails);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| covered(c)
            .last()
            .is_some_and(|&(_, b)| b >= 61)));
        assert!(core.current_transcript().unwrap().words().is_empty());
    }

    #[test]
    fn a_model_that_cant_be_used_is_said_once_and_not_tried_again() {
        let host = FakeHost::new(Behaviour::Unusable);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| c.transcription.unusable.is_some()));
        let asked = host.asked.load(Ordering::Acquire);
        for _ in 0..5 {
            core.tick_transcription();
        }
        assert_eq!(host.asked.load(Ordering::Acquire), asked);
        let why = &core.transcription.unusable.as_ref().unwrap().why;
        assert_eq!(why, "no model");
    }

    #[test]
    fn a_new_folder_forgets_every_transcript() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.want_transcription(true);
        assert!(until(&mut core, |c| !covered(c).is_empty()));
        core.details_gen += 1;
        core.tick_transcription();
        assert!(core.transcription.store.is_empty() || covered(&core).is_empty());
    }

    /// Recordings, and maybe photos, in a folder of their own; the first on screen, none playing.
    fn deck(tag: &str, names: &[&str]) -> (AppCore, crate::audio::Forced) {
        let on = crate::audio::force(true);
        let mut core = crate::app_core_impl::test_support::test_core();
        let dir = std::env::temp_dir().join(format!("blaze-339-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                std::fs::write(&p, b"fLaC").unwrap();
                p
            })
            .collect();
        core.source = Arc::new(blaze_source::FsSource::new(paths));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        (core, on)
    }

    fn show(core: &mut AppCore, item: usize) {
        core.displayed_item = Some(item);
        core.target_item = Some(item);
    }

    /// With the Transcript tab open, as the tab asks for the whole file.
    fn tab_open(core: &mut AppCore) {
        core.native_inspector = true;
        core.panels.open_inspector(InspectorTab::Transcript);
        core.transcribe_whole(true);
    }

    fn heard(core: &AppCore, item: usize) -> bool {
        let job = core.transcription.job.as_ref();
        job.is_some_and(|j| j.opened && j.key.item == item)
    }

    /// Wait for the engine to be let go on its own thread.
    fn none_open(host: &FakeHost) -> bool {
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if host.alive.load(Ordering::SeqCst) == 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// Task #339: tapping through recordings with the tab open loads no model, and the one that stays a moment
    /// is heard.
    #[test]
    fn tapping_through_recordings_loads_no_model_until_one_stays() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("tap", &["a.flac", "b.flac", "c.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        // In the past, so that `until`'s clock comes after it.
        let mut now = Instant::now() - Duration::from_secs(20);
        for i in 0..30 {
            show(&mut core, i % 3);
            core.now = now;
            core.tick_transcription();
            now += SETTLE / 4;
        }
        assert_eq!(host.made.load(Ordering::SeqCst), 0, "no model loaded");
        assert!(core.transcription.job.is_none());
        let item = 29 % 3;
        assert!(until(&mut core, |c| heard(c, item)));
        assert_eq!(host.made.load(Ordering::SeqCst), 1);
    }

    /// The moment counts from when the recording came on screen: W on one somebody has been looking at starts at once.
    #[test]
    fn a_recording_looked_at_a_while_is_heard_at_once() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("looked", &["a.flac", "b.flac"]);
        core.set_transcriber(Some(host.clone()));
        let t0 = Instant::now();
        core.now = t0;
        core.tick_transcription(); // on screen, nobody wants its words
        core.now = t0 + Duration::from_secs(5);
        tab_open(&mut core);
        core.tick_transcription();
        assert!(
            core.transcription.job.is_some(),
            "started on the first tick"
        );
    }

    /// One model loaded for recordings one after another: each job hands its engine to the next.
    #[test]
    fn recordings_one_after_another_share_one_engine() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("share", &["a.flac", "b.flac", "c.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        for item in [0, 1, 2, 0] {
            show(&mut core, item);
            assert!(until(&mut core, |c| heard(c, item)), "item {item}");
        }
        assert_eq!(host.made.load(Ordering::SeqCst), 1, "one load");
        assert_eq!(host.alive.load(Ordering::SeqCst), 1);
    }

    /// An engine is kept by the model it was opened for, not by what it calls itself: one that names itself otherwise
    /// is shared all the same.
    #[test]
    fn an_engine_that_names_itself_otherwise_is_shared_too() {
        let host = FakeHost::new(Behaviour::Answers);
        *host.calls_itself.lock().unwrap() = Some("ggml-something.bin".into());
        let (mut core, _on) = deck("named", &["a.flac", "b.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        for item in [0, 1, 0] {
            show(&mut core, item);
            assert!(until(&mut core, |c| heard(c, item)), "item {item}");
        }
        assert_eq!(host.made.load(Ordering::SeqCst), 1);
    }

    /// Kept a while for the next recording, then let go: the engine holds hundreds of MB.
    fn let_go_after_a_while(core: &mut AppCore, host: &FakeHost) {
        assert!(
            until(core, |c| c.transcription.engines.kept_model().is_some()),
            "kept"
        );
        let wake = core.tick_transcription().expect("a wake to let it go");
        assert!(wake <= Instant::now() + KEEP, "within KEEP");
        core.now = Instant::now() + KEEP + Duration::from_secs(1);
        core.tick_transcription();
        assert!(none_open(host), "let go");
        assert_eq!(core.transcription.engines.kept_model(), None);
    }

    #[test]
    fn the_engine_is_let_go_after_the_tab_closes() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("closed", &["a.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        assert!(until(&mut core, |c| heard(c, 0)));
        core.panels.toggle_inspector(InspectorTab::Transcript);
        core.transcribe_whole(false);
        let_go_after_a_while(&mut core, &host);
    }

    #[test]
    fn the_engine_is_let_go_on_photos() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("photos", &["a.flac", "b.jpg"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        assert!(until(&mut core, |c| heard(c, 0)));
        // A photo has no Transcript tab: Details shows instead.
        show(&mut core, 1);
        core.panels.open_inspector(InspectorTab::Details);
        core.transcribe_whole(false);
        let_go_after_a_while(&mut core, &host);
    }

    /// The tab stays open on something whose sound can't be had (a photo, as seen in the app with a real model): the
    /// job there never takes the engine, and the one kept goes all the same.
    #[test]
    fn the_engine_is_let_go_while_the_tab_stays_open_on_what_cant_be_heard() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("unheard", &["a.flac", "b.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        assert!(until(&mut core, |c| heard(c, 0)));
        host.no_sound.store(true, Ordering::Relaxed);
        show(&mut core, 1);
        assert!(
            until(&mut core, |c| c.transcription.unusable.is_some()),
            "it couldn't be heard"
        );
        let_go_after_a_while(&mut core, &host);
    }

    /// Another model chosen: the old engine goes before the new one is loaded, so there's one in memory at a time.
    #[test]
    fn another_model_lets_the_old_engine_go_first() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on) = deck("switch", &["a.flac"]);
        core.set_transcriber(Some(host.clone()));
        tab_open(&mut core);
        assert!(until(&mut core, |c| heard(c, 0)));
        let model = core.transcription.job.as_ref().unwrap().key.model.clone();
        let other = if model == "fast" { "good" } else { "fast" };
        core.set_transcription_model(other);
        let most = std::cell::Cell::new(0);
        assert!(until(&mut core, |c| {
            most.set(most.get().max(host.alive.load(Ordering::SeqCst)));
            heard(c, 0) && c.transcription.job.as_ref().unwrap().key.model == other
        }));
        assert_eq!(most.get(), 1, "never both");
        assert_eq!(host.made.load(Ordering::SeqCst), 2);
    }
}
