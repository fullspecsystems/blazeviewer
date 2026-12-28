//! **The list of speech models in Settings** (task #305): which there are, what each is good at, which are here,
//! how far a download has got, and which one is in use. Download, Cancel, Remove and Use. The catalog is the
//! host's ([`Transcriber::speech_downloads`]); each model is a component, fetched and kept up to date by
//! [`crate::components`], which the host was given the same catalog for.
//!
//! A model needs the engine to be heard with, and Whisper Turbo its graphics-card part too, where the host downloads
//! them ([`Transcriber::speech_parts`]): they come with it, their progress is in its row, and they go with the last
//! model that needs them.
//!
//! A model that has come is chosen at once, from the place heard (the mockup JD approved, 2026-12-26). Nothing is
//! downloaded without a click.

use super::*;
use crate::components::State;
use crate::transcription::catalog::SpeechModel;

/// What a row shows.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelState {
    /// Not downloaded: the button says Download.
    Missing,
    /// On its way, from 0 to 1: Cancel.
    Fetching(f64),
    Here,
    /// Here, and the one transcribing.
    InUse,
    /// It was wanted and didn't come, and why, in a sentence: Try Again, or Cancel.
    Failed(String),
}

impl ModelState {
    /// Whether the row offers Cancel: it's on its way, or will be tried again.
    pub fn may_be_called_off(&self) -> bool {
        matches!(self, ModelState::Fetching(_) | ModelState::Failed(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub name: &'static str,
    pub about: &'static str,
    pub credit: &'static str,
    /// In bytes, for the list ("356 MB").
    pub size: u64,
    /// It needs a graphics card to keep up with playback.
    pub gpu: bool,
    /// It's a Whisper model, which can be told to skip music and silence ([Settings::whisper_only_speech](crate::settings::Settings::whisper_only_speech)).
    pub whisper: bool,
    pub state: ModelState,
}

/// Models somebody downloaded and is waiting for: each is chosen when it's there.
#[derive(Debug, Default)]
pub struct ModelList {
    choose: Vec<&'static str>,
}

impl AppCore {
    pub(super) fn speech_downloads(&self) -> &'static [SpeechModel] {
        self.transcription
            .host
            .as_ref()
            .map_or(&[], |h| h.speech_downloads())
    }

    /// What model `m` needs to be heard with, besides its own file.
    fn parts(&self, m: &SpeechModel) -> &'static [&'static str] {
        self.transcription
            .host
            .as_ref()
            .map_or(&[], |h| h.speech_parts(m.gpu))
    }

    /// The model's file and what it needs, by id.
    fn ids(&self, m: &SpeechModel) -> Vec<&'static str> {
        let mut ids = vec![m.component.id];
        ids.extend(self.parts(m));
        ids
    }

    /// Model `m` with what it needs, as one: on its way while any of them is (as far as the least), wrong when one
    /// went wrong, there when all are. But a model nobody asked for is missing, whatever its parts are doing: the
    /// engine coming for another model isn't this one coming.
    fn speech_model_state(&self, m: &SpeechModel) -> State {
        if self.unasked(m) {
            return State::Missing;
        }
        let states: Vec<State> = (self.ids(m).iter())
            .map(|id| self.components.state(id))
            .collect();
        let fetching = states.iter().filter_map(|s| match s {
            State::Fetching(done) => Some(*done),
            _ => None,
        });
        if let Some(least) = fetching.reduce(f64::min) {
            State::Fetching(least)
        } else if states.contains(&State::Waiting) {
            State::Waiting
        } else if states.contains(&State::Missing) {
            State::Missing
        } else {
            State::Ready
        }
    }

    /// Whether model `m`'s own file is neither here nor asked for.
    fn unasked(&self, m: &SpeechModel) -> bool {
        self.components.state(m.component.id) == State::Missing
            && self.components.trouble(m.component.id, self.now).is_none()
            && !self.transcription.list.choose.contains(&m.component.id)
    }

    /// Why model `m` or a part of it didn't come. Not a part's, for a model nobody asked for.
    fn speech_model_trouble(&self, m: &SpeechModel) -> Option<String> {
        if self.unasked(m) {
            return None;
        }
        let ids = self.ids(m);
        let why = (ids.iter())
            .find_map(|id| self.components.trouble(id, self.now))
            .or_else(|| {
                ids.iter()
                    .find_map(|id| self.components.lasting_trouble(id))
            });
        why.map(str::to_string)
    }

    /// The rows of the list. Empty where the host offers no downloads (the Mac's own engine).
    pub fn speech_model_rows(&self) -> Vec<ModelRow> {
        let in_use = self.transcription_models().1;
        self.speech_downloads()
            .iter()
            .map(|m| {
                let trouble = self.speech_model_trouble(m);
                let state = match (self.speech_model_state(m), trouble) {
                    (State::Fetching(done), _) => ModelState::Fetching(done),
                    (State::Ready, _) if in_use.as_deref() == Some(m.model()) => ModelState::InUse,
                    (State::Ready, _) => ModelState::Here,
                    (State::Waiting | State::Missing, Some(why)) => ModelState::Failed(why),
                    (State::Waiting, None) => ModelState::Failed(
                        "It will come when there's an internet connection".into(),
                    ),
                    (State::Missing, None) => ModelState::Missing,
                };
                ModelRow {
                    name: m.name,
                    about: m.about,
                    credit: m.credit,
                    size: m.size(),
                    gpu: m.gpu,
                    whisper: m.component.id.starts_with("whisper"),
                    state,
                }
            })
            .collect()
    }

    /// Whether a model is downloading, so the list's progress can be redrawn.
    pub fn speech_downloading(&self) -> bool {
        let fetching = |m: &SpeechModel| matches!(self.speech_model_state(m), State::Fetching(_));
        self.speech_downloads().iter().any(fetching)
    }

    /// Download row `i` (Download, or Try Again), with what it needs. It's chosen when it has come.
    pub fn download_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        for id in self.ids(m) {
            self.components.get(id, self.now);
        }
        let choose = &mut self.transcription.list.choose;
        if !choose.contains(&m.component.id) {
            choose.push(m.component.id);
        }
    }

    /// The parts of model `m` that no other model needs: one that's there or is wanted. The graphics-card part first,
    /// before the engine it needs.
    fn parts_only_for(&self, m: &SpeechModel) -> Vec<&'static str> {
        let others: Vec<&SpeechModel> = (self.speech_downloads().iter())
            .filter(|o| o.component.id != m.component.id)
            .filter(|o| {
                self.transcription.list.choose.contains(&o.component.id)
                    || self.components.state(o.component.id) == State::Ready
            })
            .collect();
        let needed = |part: &&str| others.iter().any(|o| self.parts(o).contains(part));
        self.parts(m)
            .iter()
            .rev()
            .filter(|p| !needed(p))
            .copied()
            .collect()
    }

    /// Stop row `i`'s download, and its parts' that no other model needs. What has arrived stays, for the next time.
    pub fn cancel_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        let id = m.component.id;
        self.transcription.list.choose.retain(|w| *w != id);
        self.components.stop(id);
        // Each part alone: stopping the graphics-card part as a whole would take the engine with it, which the catalog
        // doesn't know another model is still waiting for (review, 2026-12-28).
        for part in self.parts_only_for(m) {
            self.components.stop_alone(part);
        }
    }

    /// Delete row `i`'s file, and the parts no other model needs. If it was the one in use, the next one there takes
    /// over.
    pub fn remove_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        self.cancel_speech_model(i);
        self.components.remove(m.component.id, self.now);
        for part in self.parts_only_for(m) {
            self.components.remove(part, self.now);
        }
        if self.transcription.model.as_deref() == Some(m.model()) {
            self.transcription.model = None;
        }
        if self.settings.speech_model.as_deref() == Some(m.model()) {
            self.remember_speech_model(None);
        }
    }

    /// Transcribe with row `i`, from the place heard, if it's here with what it needs.
    pub fn choose_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        if self.speech_model_state(m) == State::Ready {
            self.set_transcription_model(m.model());
        }
    }

    /// A model that has come, with what it needs, is chosen. The component layer does the fetching and wakes the loop
    /// for it.
    pub(super) fn tick_model_list(&mut self) -> Option<Instant> {
        let waiting = self.transcription.list.choose.clone();
        let models = self.speech_downloads();
        for id in waiting {
            let Some(i) = models.iter().position(|m| m.component.id == id) else {
                continue;
            };
            if self.speech_model_state(&models[i]) != State::Ready {
                continue;
            }
            self.transcription.list.choose.retain(|w| *w != id);
            self.choose_speech_model(i);
            self.emit_panels_changed();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::transcription::tests::FakeHost;
    use super::*;
    use crate::components::tests::{component, roots};
    use crate::components::{Components, Kind};
    use crate::model_files::tests::{models, server, set, Does};
    use crate::transcription::fake::Behaviour;

    /// A host whose catalog is one model served by the little test server.
    fn core_with(does: Does, name: &str) -> (AppCore, PathBuf) {
        let (address, _) = server(does);
        let part = component("test-model", Kind::Data, set(address, &["model.bin"]), &[]);
        let catalog: &'static [SpeechModel] = Box::leak(Box::new([SpeechModel {
            name: "Test",
            about: "For the tests",
            credit: "Nobody",
            gpu: false,
            component: part,
        }]));
        let dir = models(name);
        let mut host = FakeHost::with_downloads(Behaviour::Answers, catalog);
        // Like a real host's folder: what came is among its models, after one of its own.
        Arc::get_mut(&mut host).unwrap().models.push("model".into());
        let mut core = crate::app_core_impl::test_support::test_core();
        core.components = Components::new(vec![part], roots(&dir));
        core.set_transcriber(Some(host));
        (core, dir)
    }

    fn until(core: &mut AppCore, done: impl Fn(&[ModelRow]) -> bool) -> Vec<ModelRow> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            core.now = Instant::now();
            core.components.tick(core.now);
            core.tick_model_list();
            let rows = core.speech_model_rows();
            if done(&rows) || Instant::now() > end {
                return rows;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_download_comes_and_is_chosen_and_remove_takes_it_away() {
        let (mut core, dir) = core_with(Does::Well, "list-well");
        assert_eq!(core.speech_model_rows()[0].state, ModelState::Missing);
        core.download_speech_model(0);
        let rows = until(&mut core, |r| {
            !matches!(r[0].state, ModelState::Fetching(_) | ModelState::Missing)
        });
        assert_eq!(
            rows[0].state,
            ModelState::InUse,
            "chosen as soon as it came"
        );
        assert_eq!(core.transcription.model.as_deref(), Some("model"));
        core.remove_speech_model(0);
        let rows = until(&mut core, |r| r[0].state == ModelState::Missing);
        assert_eq!(rows[0].state, ModelState::Missing);
        assert_eq!(core.transcription.model, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_that_fails_says_why_and_can_be_tried_again() {
        let (mut core, dir) = core_with(Does::Status(429), "list-busy");
        core.download_speech_model(0);
        let rows = until(&mut core, |r| matches!(r[0].state, ModelState::Failed(_)));
        let ModelState::Failed(why) = &rows[0].state else {
            panic!("{rows:?}");
        };
        assert!(!why.is_empty());
        core.cancel_speech_model(0);
        assert!(core.transcription.list.choose.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A download that can't come by itself, such as one the server doesn't have or one with no room on the disk: its
    /// reason was said for 12 seconds, then the row said it would come with an internet connection, and only Try Again
    /// was offered (0.11.1 review). The reason stays, and it can be called off.
    #[test]
    fn a_download_that_wont_come_by_itself_keeps_its_reason_and_can_be_called_off() {
        let (mut core, dir) = core_with(Does::Status(404), "list-gone");
        core.download_speech_model(0);
        let rows = until(&mut core, |r| matches!(r[0].state, ModelState::Failed(_)));
        let ModelState::Failed(why) = &rows[0].state else {
            panic!("{rows:?}");
        };
        assert!(why.contains("404"), "{why}");
        core.now += crate::components::SAID * 2;
        core.components.tick(core.now);
        let rows = core.speech_model_rows();
        assert_eq!(
            rows[0].state,
            ModelState::Failed(why.clone()),
            "the same reason, later"
        );
        assert!(rows[0].state.may_be_called_off());
        core.cancel_speech_model(0);
        assert_eq!(core.speech_model_rows()[0].state, ModelState::Missing);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_chosen_model_is_remembered_and_a_settings_window_keeps_it() {
        let (mut core, dir) = core_with(Does::Well, "list-kept");
        assert!(
            !core.persist_prefs,
            "a test core never writes settings.toml"
        );
        let stale = core.settings.clone();
        core.download_speech_model(0);
        until(&mut core, |r| r[0].state == ModelState::InUse);
        assert_eq!(core.settings.speech_model.as_deref(), Some("model"));
        // A Settings window that was open from before sends its copy back: the choice stays.
        core.apply_settings(stale);
        assert_eq!(core.settings.speech_model.as_deref(), Some("model"));
        // The next start: nothing chosen in memory, the saved one is used.
        core.transcription.model = None;
        assert_eq!(core.transcription_models().1.as_deref(), Some("model"));
        core.remove_speech_model(0);
        assert_eq!(
            core.settings.speech_model, None,
            "a removed model is forgotten"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two models, one on the graphics card, and the engine and its graphics-card part as the host's components.
    fn core_with_parts(name: &str) -> (AppCore, PathBuf) {
        core_with_parts_from(name, Does::Well)
    }

    fn core_with_parts_from(name: &str, does: Does) -> (AppCore, PathBuf) {
        let (address, _) = server(does);
        let quick = component("quick", Kind::Data, set(address, &["quick.bin"]), &[]);
        let big = component("big", Kind::Data, set(address, &["big.bin"]), &[]);
        let engine = component(
            "engine",
            Kind::Code(1),
            set(address, &["engine/e.dll"]),
            &[],
        );
        let card = component(
            "card",
            Kind::Code(1),
            set(address, &["engine/c.dll"]),
            &["engine"],
        );
        let model = |name, gpu, component| SpeechModel {
            name,
            about: "",
            credit: "",
            gpu,
            component,
        };
        let catalog: &'static [SpeechModel] = Box::leak(Box::new([
            model("Quick", false, quick),
            model("Big", true, big),
        ]));
        let dir = models(name);
        let mut host = FakeHost::with_downloads(Behaviour::Answers, catalog);
        let own = Arc::get_mut(&mut host).unwrap();
        own.models.extend(["quick".into(), "big".into()]);
        own.parts = (&["engine"], &["engine", "card"]);
        let mut core = crate::app_core_impl::test_support::test_core();
        core.components = Components::new(vec![quick, big, engine, card], roots(&dir));
        core.set_transcriber(Some(host));
        (core, dir)
    }

    #[test]
    fn the_engine_comes_with_a_model_and_goes_with_the_last_that_needs_it() {
        let (mut core, dir) = core_with_parts("list-parts");
        let ready = |core: &AppCore, id| core.components.state(id) == State::Ready;
        core.download_speech_model(1);
        let rows = until(&mut core, |r| r[1].state == ModelState::InUse);
        assert_eq!(rows[1].state, ModelState::InUse, "{rows:?}");
        assert!(ready(&core, "engine") && ready(&core, "card"));
        assert_eq!(
            rows[0].state,
            ModelState::Missing,
            "the other model didn't come with them"
        );
        core.download_speech_model(0);
        until(&mut core, |r| r[0].state == ModelState::InUse);
        // The big one goes: its graphics-card part with it, the engine stays for the quick one.
        core.remove_speech_model(1);
        until(&mut core, |r| r[1].state == ModelState::Missing);
        assert_eq!(core.components.state("card"), State::Missing);
        assert!(ready(&core, "engine") && ready(&core, "quick"));
        core.remove_speech_model(0);
        until(&mut core, |r| r[0].state == ModelState::Missing);
        assert_eq!(
            core.components.state("engine"),
            State::Missing,
            "nothing needs it now"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_model_without_its_engine_isnt_there_yet() {
        let (mut core, dir) = core_with_parts("list-no-engine");
        core.components.get("quick", Instant::now());
        let end = Instant::now() + Duration::from_secs(20);
        while !core_ready(&core, "quick") && Instant::now() < end {
            core.components.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(core.speech_model_rows()[0].state, ModelState::Missing);
        core.download_speech_model(0);
        let rows = until(&mut core, |r| r[0].state == ModelState::InUse);
        assert_eq!(
            rows[0].state,
            ModelState::InUse,
            "Download brought the engine"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The engine downloading for one model isn't the other model downloading: that one still says Download (JD saw
    /// both rows count up when only Whisper Turbo was clicked).
    #[test]
    fn a_model_nobody_asked_for_isnt_downloading_with_the_engine() {
        let (mut core, dir) = core_with_parts_from("list-shared-engine", Does::Sleeps);
        core.download_speech_model(1);
        let mut saw_big = false;
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            core.now = Instant::now();
            core.components.tick(core.now);
            let rows = core.speech_model_rows();
            assert_eq!(rows[0].state, ModelState::Missing, "{rows:?}");
            saw_big |= matches!(rows[1].state, ModelState::Fetching(_));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_big, "the clicked one shows its download");
        core.cancel_speech_model(1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Cancelling the big model while both are coming leaves the engine to the quick one, which still needs it (review,
    /// 2026-12-28): only the big one's graphics-card part stops.
    #[test]
    fn cancelling_one_model_keeps_the_engine_the_other_is_waiting_for() {
        let (mut core, dir) = core_with_parts_from("list-cancel-shared", Does::Sleeps);
        core.download_speech_model(0);
        core.download_speech_model(1);
        core.now = Instant::now();
        core.components.tick(core.now);
        core.cancel_speech_model(1);
        core.components.tick(core.now);
        let coming = |id| {
            matches!(
                core.components.state(id),
                State::Fetching(_) | State::Waiting
            )
        };
        assert!(coming("quick"), "{:?}", core.components.state("quick"));
        assert!(coming("engine"), "{:?}", core.components.state("engine"));
        assert!(!coming("card"), "{:?}", core.components.state("card"));
        assert!(matches!(
            core.speech_model_rows()[0].state,
            ModelState::Fetching(_)
        ));
        core.cancel_speech_model(0);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn core_ready(core: &AppCore, id: &str) -> bool {
        core.components.state(id) == State::Ready
    }

    #[test]
    fn without_a_catalog_there_is_no_list() {
        let mut core = crate::app_core_impl::test_support::test_core();
        assert!(core.speech_model_rows().is_empty());
        core.set_transcriber(Some(FakeHost::new(Behaviour::Answers)));
        assert!(
            core.speech_model_rows().is_empty(),
            "a host that offers none"
        );
        core.download_speech_model(0);
        assert!(!core.speech_downloading());
    }
}
